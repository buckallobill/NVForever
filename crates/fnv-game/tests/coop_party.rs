//! Party mode (`fnv_game::coop_party`): the host's world runs a guest's conversation, with
//! the guest's items standing for the player's while it does. A synthetic plugin built in
//! memory: a clerk who takes a key item for caps and sets a quest stage, a topic that only
//! offers itself to whoever carries the key, and one that offers itself to anyone. No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::{Notice, Refusal, Reply, Request, Then, Told, GOODBYE_WAIT, MIN_GAP, REFRESH_RETRY, WAIT};
use fnv_game::data::{info_flag, topic_type};
use fnv_game::game::{menus, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const KEY: u32 = 0x700;
const DELIVERY_PERK: u32 = 0x702;
const CASH: u32 = 0x701;
const QC: u32 = 0x900;
const CLERK: u32 = 0x920;
const CLERK_REF: u32 = 0x320;
const CELL: u32 = 0x200;
const GREETING: u32 = 0x930;
const GOODBYE: u32 = 0x931;
const T_DELIVER: u32 = 0x932;
const T_CHAT: u32 = 0x933;
const T_SPEECH: u32 = 0x934;
const T_REPAIR: u32 = 0x935;
const T_TRADE: u32 = 0x936;
const TACT_BASE: u32 = 0x940;
const TACT_REF: u32 = 0x340;
const T_ASK: u32 = 0x937;
const T_YES: u32 = 0x938;
const I_HELLO: u32 = 0xA01;
const I_BYE: u32 = 0xA02;
const I_DELIVER: u32 = 0xA03;
const I_CHAT: u32 = 0xA04;
const I_SPEECH: u32 = 0xA05;
const I_REPAIR: u32 = 0xA06;
const I_TRADE: u32 = 0xA07;
const I_ASK: u32 = 0xA08;
const I_YES: u32 = 0xA09;
const T_FAREWELL: u32 = 0x939;
const I_FAREWELL: u32 = 0xA0A;
const T_HIRE: u32 = 0x93A;
const I_HIRE: u32 = 0xA0B;
const I_INTRO: u32 = 0xA0C;
const I_WELCOME: u32 = 0xA0D;
const T_MOVE: u32 = 0x93D;
const I_MOVE: u32 = 0xA10;
const T_CHARGE: u32 = 0x93E;
const I_CHARGE: u32 = 0xA11;
const T_PRIZE: u32 = 0x93F;
const I_PRIZE: u32 = 0xA12;
const MOVE_PERK: u32 = 0x703;
const CHARGE_PERK: u32 = 0x704;
const T_MODDED: u32 = 0x93F + 0x20;
const I_MODDED: u32 = 0xA13;
const MODDED_PERK: u32 = 0x705;
const S_QUEST: u32 = 0x954;
const M_BOX: u32 = 0x960;
const T_LEAVE: u32 = 0x93B;
const I_LEAVE: u32 = 0xA0E;
const T_JOIN: u32 = 0x93C;
const I_JOIN: u32 = 0xA0F;
const S_BOX: u32 = 0x950;
const BOX_BASE: u32 = 0x951;
const BOX_REF: u32 = 0x351;
/// A second box whose script does not name the clerk.
const S_OTHER: u32 = 0x952;
const OTHER_BASE: u32 = 0x953;
const OTHER_REF: u32 = 0x353;

const ADD_ITEM: u16 = 0x1002;
const REWARD_XP: u16 = 0x1177;
const REMOVE_ITEM: u16 = 0x1052;
const SET_STAGE: u16 = 0x1039;
const SHOW_REPAIR_MENU: u16 = 0x117A;
const SHOW_BARTER_MENU: u16 = 0x1173;
const SET_PLAYER_TEAMMATE: u16 = 0x11C5;
const KILL_ACTOR: u16 = 0x108B;
const GET_ITEM_COUNT: u16 = 47;
const GET_ACTOR_VALUE: u16 = 14;
const GET_STAGE: u16 = 58;
const GET_QUEST_VARIABLE: u16 = 79;
const ADD_PERK: u16 = 0x1176;
const GET_IN_SAME_CELL: u16 = 32;
const SHOW_MESSAGE: u16 = 0x1059;
const SPEECH: u32 = 43;

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// `player.<op> <ref slot> <count>`: the player is SCRO 1.
fn item_call(op: u16, item_slot: u16, count: i32) -> Vec<u8> {
    let params = [le16(2), vec![b'r'], le16(item_slot), vec![b'n'], count.to_le_bytes().to_vec()].concat();
    [le16(0x1C), le16(1), st(op, &params)].concat()
}

/// `SetStage <quest slot> <stage>`.
fn set_stage(slot: u16, stage: i32) -> Vec<u8> {
    st(SET_STAGE, &[le16(2), vec![b'r'], le16(slot), vec![b'n'], stage.to_le_bytes().to_vec()].concat())
}

/// A condition `GetItemCount item >= 1` run on the target (the player).
fn carries(item: u32) -> Subrecord {
    let mut d = vec![0x60u8, 0, 0, 0];
    d.extend(1f32.to_le_bytes());
    d.extend(GET_ITEM_COUNT.to_le_bytes());
    d.extend([0, 0]);
    d.extend(item.to_le_bytes());
    d.extend([0u8; 4]);
    d.extend(1u32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"CTDA", d)
}

/// A condition `GetActorValue Speech >= 50` run on the target (the player).
fn speaks_well() -> Subrecord {
    let mut d = vec![0x60u8, 0, 0, 0];
    d.extend(50f32.to_le_bytes());
    d.extend(GET_ACTOR_VALUE.to_le_bytes());
    d.extend([0, 0]);
    d.extend(SPEECH.to_le_bytes());
    d.extend([0u8; 4]);
    d.extend(1u32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"CTDA", d)
}

/// A condition on the subject (the speaker): `function param <cmp> value`, `cmp` the CTDA's
/// type byte (0x00 equal, 0x60 greater or equal).
fn on_speaker(cmp: u8, value: f32, function: u16, param: u32) -> Subrecord {
    let mut d = vec![cmp, 0, 0, 0];
    d.extend(value.to_le_bytes());
    d.extend(function.to_le_bytes());
    d.extend([0, 0]);
    d.extend(param.to_le_bytes());
    d.extend([0u8; 4]);
    d.extend(0u32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"CTDA", d)
}

/// The greeting's conditions ([`Opts`]).
fn hello_conds(needs_key: bool, story: bool) -> Vec<Subrecord> {
    let mut c = Vec::new();
    if needs_key {
        c.push(carries(KEY));
    }
    if story {
        c.push(on_speaker(0x60, 10.0, GET_STAGE, QC));
        c.push(on_speaker(0x00, 1.0, GET_IN_SAME_CELL, FormId::PLAYER_REF.0));
    }
    c
}

fn info(id: u32, flags: u16, text: &str, conds: Vec<Subrecord>, end: Vec<Subrecord>) -> Vec<u8> {
    info_with_begin(id, flags, text, conds, unit(0, &[], &[], &[]), end)
}

fn info_with_begin(id: u32, flags: u16, text: &str, conds: Vec<Subrecord>, begin: Vec<Subrecord>, end: Vec<Subrecord>) -> Vec<u8> {
    let trdt = [u32b(0), u32b(50), vec![0; 4], vec![1, 0, 0, 0], u32b(0), vec![0; 4]].concat();
    let mut s = vec![sub(b"DATA", vec![0, 0, flags as u8, (flags >> 8) as u8]), sub(b"QSTI", u32b(QC))];
    s.extend([sub(b"TRDT", trdt), sub(b"NAM1", z(text)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))]);
    s.extend(conds);
    s.extend(begin);
    s.push(sub(b"NEXT", vec![]));
    s.extend(end);
    s.push(sub(b"ANAM", u32b(CLERK)));
    record(b"INFO", 0, id, &s)
}

fn topic(id: u32, edid: &str, ty: u8, flags: u8, lines: Vec<u8>) -> Vec<u8> {
    let s = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![ty, flags])];
    [record(b"DIAL", 0, id, &s), group(id.to_le_bytes(), 7, &lines)].concat()
}

/// What the fixture's clerk has.
#[derive(Clone, Copy, Default)]
struct Opts {
    hello_flags: u16,
    /// A trade topic (its result opens the barter menu).
    trade: bool,
    /// The trade line is flagged Goodbye, as a vendor's usually is.
    goodbye_trade: bool,
    /// The unflagged trade line is the clerk's answer to the GOODBYE topic.
    trade_is_goodbye_topic: bool,
    /// A question with a yes of its own (a line's own choices).
    submenu: bool,
    /// The greeting is for whoever carries the key: no one else is greeted at all.
    hello_needs_key: bool,
    /// An intercom (a talking activator) beside the clerk.
    intercom: bool,
    /// No repair topic. A guest may use a repairer's line on its own game (`Game::guest_lines`),
    /// so a fixture with one always has a line for the guest.
    no_repair: bool,
    /// A top-level farewell of the clerk's own: flagged Goodbye, no choices.
    farewell: bool,
    /// The clerk is a companion: a hire line whose result is `ClerkREF.SetPlayerTeammate 1`.
    companion: bool,
    /// The hire topic is no top-level topic: only the clerk's introduction offers it, a
    /// Say Once greeting whose result sets the quest's stage 10 (as Veronica's sets her
    /// quit check's thresholds, #8570).
    intro_hire: bool,
    /// The introduction is said only to whoever carries the key.
    intro_needs_key: bool,
    /// The introduction is said only before the stage its own result sets.
    intro_before_stage: bool,
    /// The introduction offers no choice: it goes on, as its follow-up (TCFU), to a
    /// greeting line that offers the hire (as Veronica's introduction goes on through a
    /// follow-up toward her hire, #8570).
    intro_follow_up: bool,
    /// The greeting is a story step's (#8918, Trudy's in Ghost Town Gunfight): said once the
    /// quest is at stage 10, to a player in the clerk's cell (`GetStage QClerk >= 10`,
    /// `GetInSameCell PlayerRef == 1`, both on the clerk).
    hello_story: bool,
    /// The Speech response also requires the player to be in the clerk's cell.
    speech_in_cell: bool,
    /// Two triggers beside the clerk that take the player's controls every frame the player
    /// is inside, as V22AngelaWilliamsTalkTrigger does (#6807): one while the clerk lives (its
    /// script names the clerk), one whatever the clerk does.
    boxes: bool,
    delivery_rewards: bool,
    /// The greeting's result kills the clerk (`ClerkREF.KillActor`).
    hello_kills: bool,
    /// Two lessons, each a perk no level-up offers: one said once, one until the
    /// quest variable its script sets; and a said-once prize, a perk with caps.
    lessons: bool,
    /// Two lines that show a message box: a Goodbye as it begins, whose end script sets the
    /// quest's stage 10, and one as it ends, which goes on to a choice of its own.
    message_lines: bool,
}

/// A script compiled from its source at load (it declares a string variable, which makes
/// the build compile it).
fn source_script(fid: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[(1, "sSource", 0)], &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn plugin_bytes(o: Opts, hello_end: Vec<Subrecord>, farewell_end: Vec<Subrecord>) -> Vec<u8> {
    let Opts { hello_flags, trade, goodbye_trade, trade_is_goodbye_topic, submenu, hello_needs_key, intercom, no_repair, farewell, companion, intro_hire, intro_needs_key, intro_before_stage, intro_follow_up, hello_story, boxes, delivery_rewards, speech_in_cell, hello_kills, lessons, message_lines } = o;
    let misc = |id: u32, edid: &str| record(b"MISC", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())]);
    let reward = |value: i32| st(0x1204, &[le16(1), vec![b'n'], value.to_le_bytes().to_vec()].concat());
    let mut quest = vec![sub(b"EDID", z("QClerk")), sub(b"DATA", [vec![1u8, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat()), sub(b"INDX", 10i16.to_le_bytes().to_vec()), sub(b"QSDT", vec![0])];
    if delivery_rewards {
        quest.extend(unit(0, &reward(-10), &[], &[]));
    }
    if lessons {
        quest.push(sub(b"SCRI", u32b(S_QUEST)));
    }
    let qust = record(b"QUST", 0, QC, &quest);
    // `player.AddPerk <perk>` (SCRO 1, 2), then `set QClerk.bTaught to 1` (SCRO 3).
    let teach = |perk: u32, more: Vec<u8>| {
        let add = [le16(0x1C), le16(1), st(ADD_PERK, &[le16(1), vec![b'r'], le16(2)].concat())].concat();
        let taught = set([vec![b'r'], le16(3), var(b's', 1)].concat(), ex(&[a("1")]));
        unit(0, &[add, taught, more].concat(), &[], &[FormId::PLAYER_REF.0, perk, QC, CASH])
    };
    let untaught = || {
        let mut d = vec![0u8; 4];
        d.extend([0f32.to_le_bytes().to_vec(), le16(GET_QUEST_VARIABLE), le16(0), u32b(QC), u32b(1), u32b(0), u32b(0)].concat());
        sub(b"CTDA", d)
    };
    let lesson_topics = if lessons {
        [
            topic(T_MOVE, "TestMove", topic_type::TOPIC, 2, info(I_MOVE, info_flag::SAY_ONCE, "Teach me", vec![], teach(MOVE_PERK, vec![]))),
            topic(T_CHARGE, "TestCharge", topic_type::TOPIC, 2, info(I_CHARGE, 0, "Teach me too", vec![untaught(), carries(KEY)], teach(CHARGE_PERK, vec![]))),
            // As two mods make Ranger Andy's: held back by the variable it sets, and with XP.
            topic(T_MODDED, "TestModded", topic_type::TOPIC, 2, info(I_MODDED, info_flag::SAY_ONCE, "Teach me more", vec![untaught()], teach(MODDED_PERK, st(REWARD_XP, &[le16(1), vec![b'n'], 30i32.to_le_bytes().to_vec()].concat())))),
            topic(T_PRIZE, "TestPrize", topic_type::TOPIC, 2, info(I_PRIZE, info_flag::SAY_ONCE, "My prize", vec![], teach(MOVE_PERK, item_call(ADD_ITEM, 4, 50)))),
        ]
        .concat()
    } else {
        Vec::new()
    };
    let npc = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, CLERK, &[sub(b"EDID", z("Clerk"))])].concat();
    // Delivering the key: it is taken from the player, caps are paid, the quest moves on.
    let body = [item_call(REMOVE_ITEM, 2, 1), item_call(ADD_ITEM, 3, 50), set_stage(4, 10)].concat();
    let deliver = if delivery_rewards {
        // RewardKarma before and after SetStage, then player.AddPerk (SCRO 5).
        let perk = [le16(0x1C), le16(1), st(0x1176, &[le16(1), vec![b'r'], le16(5)].concat())].concat();
        unit(0, &[reward(2), body, reward(7), perk].concat(), &[], &[FormId::PLAYER_REF.0, KEY, CASH, QC, DELIVERY_PERK])
    } else {
        unit(0, &body, &[], &[FormId::PLAYER_REF.0, KEY, CASH, QC])
    };
    // A repair service: its result opens a menu, on the screen of the game that runs it.
    let repair = unit(0, &[le16(0x1C), le16(1), st(SHOW_REPAIR_MENU, &le16(0))].concat(), &[], &[FormId::PLAYER_REF.0]);
    // A vendor's trade: its result opens the barter menu, which a guest runs on its own game.
    let barter = unit(0, &[le16(0x1C), le16(1), st(SHOW_BARTER_MENU, &le16(0))].concat(), &[], &[FormId::PLAYER_REF.0]);
    let trade_line = info(I_TRADE, if goodbye_trade { info_flag::GOODBYE } else { 0 }, "Let's trade", vec![], barter);
    let (goodbye_line, trade_topic) = if trade_is_goodbye_topic {
        (trade_line, Vec::new())
    } else {
        let bye = info(I_BYE, info_flag::GOODBYE, "Bye", vec![], unit(0, &[], &[], &[]));
        let trade_topic = if trade { topic(T_TRADE, "TestTrade", topic_type::TOPIC, 2, trade_line) } else { Vec::new() };
        (bye, trade_topic)
    };
    let ask = if submenu {
        [
            topic(T_ASK, "TestAsk", topic_type::TOPIC, 2, info(I_ASK, 0, "Will you help?", vec![sub(b"TCLT", u32b(T_YES))], unit(0, &[], &[], &[]))),
            topic(T_YES, "TestYes", topic_type::TOPIC, 0, info(I_YES, 0, "Yes", vec![], unit(0, &[], &[], &[]))),
        ]
        .concat()
    } else {
        Vec::new()
    };
    let hire = unit(0, &[le16(0x1C), le16(1), st(SET_PLAYER_TEAMMATE, &[le16(1), vec![b'n'], 1i32.to_le_bytes().to_vec()].concat())].concat(), &[], &[CLERK_REF]);
    let hire_flags = if intro_hire { 0 } else { 2 };
    let hire_topic = if companion { topic(T_HIRE, "TestHire", topic_type::TOPIC, hire_flags, info(I_HIRE, 0, "Come with me", vec![], hire)) } else { Vec::new() };
    // The introduction: said once, it offers the hire and moves the quest on.
    let intro = if intro_hire {
        let mut conds = vec![sub(if intro_follow_up { b"TCFU" } else { b"TCLT" }, u32b(if intro_follow_up { I_WELCOME } else { T_HIRE }))];
        if intro_needs_key {
            conds.push(carries(KEY));
        }
        if intro_before_stage {
            conds.push(on_speaker(0x00, 0.0, GET_STAGE, QC));
        }
        let mut lines = info(I_INTRO, info_flag::SAY_ONCE, "Haven't seen you before", conds, unit(0, &set_stage(1, 10), &[], &[QC]));
        if intro_follow_up {
            lines.extend(info(I_WELCOME, 0, "Glad to meet you", vec![sub(b"TCLT", u32b(T_HIRE))], unit(0, &[], &[], &[])));
        }
        lines
    } else {
        Vec::new()
    };
    let hello_result = if hello_kills { unit(0, &[le16(0x1C), le16(1), st(KILL_ACTOR, &le16(0))].concat(), &[], &[CLERK_REF]) } else { hello_end };
    let show_box = || unit(0, &st(SHOW_MESSAGE, &[le16(1), vec![b'r'], le16(1), le16(0), 0i32.to_le_bytes().to_vec()].concat()), &[], &[M_BOX]);
    let message_topics = if message_lines {
        [
            topic(T_LEAVE, "TestLeave", topic_type::TOPIC, 2, info_with_begin(I_LEAVE, info_flag::GOODBYE, "I'm leaving", vec![], show_box(), unit(0, &set_stage(1, 10), &[], &[QC]))),
            topic(T_JOIN, "TestJoin", topic_type::TOPIC, 2, info(I_JOIN, 0, "I'm in", vec![sub(b"TCLT", u32b(T_YES))], show_box())),
        ]
        .concat()
    } else {
        Vec::new()
    };
    let top_level = 2u8;
    let farewell = if farewell { topic(T_FAREWELL, "TestFarewell", topic_type::TOPIC, top_level, info(I_FAREWELL, info_flag::GOODBYE, "See you", vec![], farewell_end)) } else { Vec::new() };
    let mut speech_conds = vec![speaks_well()];
    if speech_in_cell {
        speech_conds.push(on_speaker(0x00, 1.0, GET_IN_SAME_CELL, FormId::PLAYER_REF.0));
    }
    let dial = [
        topic(GREETING, "GREETING", topic_type::TOPIC, 0, [intro, info(I_HELLO, hello_flags, "Welcome", hello_conds(hello_needs_key, hello_story), hello_result)].concat()),
        topic(GOODBYE, "GOODBYE", topic_type::CONVERSATION, 0, goodbye_line),
        topic(T_DELIVER, "TestDeliver", topic_type::TOPIC, top_level, info(I_DELIVER, 0, "Here is the key", vec![carries(KEY)], deliver)),
        topic(T_CHAT, "TestChat", topic_type::TOPIC, top_level, info(I_CHAT, 0, "Nice weather", vec![], unit(0, &[], &[], &[]))),
        topic(T_SPEECH, "TestSpeech", topic_type::TOPIC, top_level, info(I_SPEECH, 0, "Let me persuade you", speech_conds, unit(0, &[], &[], &[]))),
        if no_repair { Vec::new() } else { topic(T_REPAIR, "TestRepair", topic_type::TOPIC, top_level, info(I_REPAIR, 0, "I can repair that", vec![], repair)) },
        trade_topic,
        ask,
        farewell,
        hire_topic,
        lesson_topics,
        message_topics,
    ]
    .concat();
    let placed = record(b"ACHR", 0, CLERK_REF, &[sub(b"EDID", z("ClerkREF")), sub(b"NAME", u32b(CLERK)), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("ClerkCell"))]);
    let intercom_ref = if intercom { record(b"REFR", 0, TACT_REF, &[sub(b"EDID", z("IntercomREF")), sub(b"NAME", u32b(TACT_BASE)), sub(b"DATA", vec![0; 24])]) } else { Vec::new() };
    let acti = |id: u32, edid: &str, script: u32| record(b"ACTI", 0, id, &[sub(b"EDID", z(edid)), sub(b"SCRI", u32b(script))]);
    let box_ref = |id: u32, edid: &str, base: u32| record(b"REFR", 0, id, &[sub(b"EDID", z(edid)), sub(b"NAME", u32b(base)), sub(b"DATA", vec![0; 24])]);
    let (box_refs, box_forms) = if boxes {
        let scripts = [
            source_script(S_BOX, "ClerkBoxScript", "begin OnTrigger player\nif ClerkREF.GetDead == 0\nDisablePlayerControls\nendif\nend\n"),
            source_script(S_OTHER, "OtherBoxScript", "begin OnTrigger player\nDisablePlayerControls\nend\n"),
        ];
        let bases = [acti(BOX_BASE, "ClerkBox", S_BOX), acti(OTHER_BASE, "OtherBox", S_OTHER)];
        ([box_ref(BOX_REF, "ClerkBoxREF", BOX_BASE), box_ref(OTHER_REF, "OtherBoxREF", OTHER_BASE)].concat(), [top(b"SCPT", &scripts.concat()), top(b"ACTI", &bases.concat())].concat())
    } else {
        (Vec::new(), Vec::new())
    };
    let tact = if intercom { top(b"TACT", &record(b"TACT", 0, TACT_BASE, &[sub(b"EDID", z("Intercom"))])) } else { Vec::new() };
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &[placed, intercom_ref, box_refs].concat()));
    [
        tes4(),
        top(b"MISC", &[misc(KEY, "TestKey"), misc(CASH, "TestCash")].concat()),
        if delivery_rewards { top(b"PERK", &record(b"PERK", 0, DELIVERY_PERK, &[sub(b"EDID", z("DeliveryPerk")), sub(b"DATA", vec![0, 1, 1, 1, 0])])) } else { Vec::new() },
        if lessons {
            let perk = |id: u32, edid: &str| record(b"PERK", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![0, 0, 1, 0, 0])]);
            let quest_script = record(b"SCPT", 0, S_QUEST, &[vec![sub(b"EDID", z("QClerkScript"))], unit(1, &script(&[]), &[(1, "bTaught", 1)], &[])].concat());
            [top(b"SCPT", &quest_script), top(b"PERK", &[perk(MOVE_PERK, "TestMovePerk"), perk(CHARGE_PERK, "TestChargePerk"), perk(MODDED_PERK, "TestModdedPerk")].concat())].concat()
        } else {
            Vec::new()
        },
        top(b"NPC_", &npc),
        top(b"QUST", &qust),
        tact,
        box_forms,
        if message_lines { top(b"MESG", &record(b"MESG", 0, M_BOX, &[sub(b"EDID", z("TestBoxMsg")), sub(b"DESC", z("A test message.")), sub(b"DNAM", u32b(1))])) } else { Vec::new() },
        top(b"DIAL", &dial),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    fixture_opts(Opts::default())
}

fn fixture_with(hello_flags: u16, trade: bool) -> Fixture {
    fixture_opts(Opts { hello_flags, trade, no_repair: true, ..Opts::default() })
}

fn fixture_opts(o: Opts) -> Fixture {
    fixture_with_ends(o, unit(0, &[], &[], &[]), unit(0, &[], &[], &[]))
}

fn fixture_with_ends(o: Opts, hello_end: Vec<Subrecord>, farewell_end: Vec<Subrecord>) -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(o, hello_end, farewell_end), "Party.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    // The boxes' scripts are compiled from their source, which is counted.
    assert!(o.boxes || data.issues.is_empty(), "{:?}", data.issues);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture, guest: bool) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.coop_guest = guest;
    // The fixture's reference has no cell of its own: put it in the shop.
    g.world.get(FormId(CLERK_REF)).unwrap().cell = Some(FormId(CELL));
    g
}

/// A host's world with a guest's actor `at` units from the clerk.
fn host_with_guest(f: &Fixture, at: f32) -> (Game<'_>, FormId) {
    let mut g = game(f, false);
    let guest = g.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [at, 0.0, 0.0], [0.0; 3], 1).unwrap();
    g.coop_actors.insert(guest, "Guest".into());
    (g, guest)
}

fn items(list: &[(u32, i32)]) -> BTreeMap<FormId, i32> {
    list.iter().map(|&(i, n)| (FormId(i), n)).collect()
}

fn clerk() -> FormId {
    FormId(CLERK_REF)
}

fn choices(r: &Reply) -> Vec<FormId> {
    match &r.then {
        Then::Choices { choices, .. } => choices.iter().map(|c| c.info).collect(),
        other => panic!("not choices: {other:?}"),
    }
}

fn count(g: &mut Game, who: FormId, item: u32) -> i32 {
    g.world.item_count(who, FormId(item)).unwrap()
}

fn open(g: &mut Game, guest: FormId, carried: &[(u32, i32)]) -> Reply {
    g.party_open(1, Some(guest), &items(carried), clerk())
}

/// A moment later on the guest's real clock: past [`MIN_GAP`], so a new request may go out.
fn later(g: &mut Game) {
    g.party.clock += 1.0;
}

/// A guest's game in a talk with the clerk the host runs, its greeting said, choices shown.
fn talking<'a>(f: &'a Fixture, host: &mut Game, stand_in: FormId) -> Game<'a> {
    let mut guest = game(f, true);
    guest.party.remote = true;
    host.party.talks.clear();
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(open(host, stand_in, &[]));
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    guest.party.out.clear();
    later(&mut guest);
    guest
}

fn shown(g: &Game) -> Vec<FormId> {
    g.dialogue.as_ref().map(|c| c.choices.iter().map(|c| c.info).collect()).unwrap_or_default()
}

#[test]
fn interrupted_guest_delivery_cannot_run_a_new_line() {
    let f = fixture();
    for dead in [true, false] {
        let (mut host, guest) = host_with_guest(&f, 100.0);
        host.coop_game = true;
        let carried = [(KEY, 1)];
        let r = open(&mut host, guest, &carried);
        let at = choices(&r).iter().position(|&i| i == FormId(I_DELIVER)).unwrap();
        if dead {
            host.extra.entry(clerk()).or_default().dead = true;
        } else {
            host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
        }
        let r = host.party_pick(1, Some(guest), &items(&carried), at, FormId(I_DELIVER));
        assert_eq!(r.then, Then::Refused(Refusal::NoTalk));
        assert!(r.items.is_empty() && r.lines.is_empty());
        assert!(!host.party.talks.contains_key(&1));
        assert!(!host.party.echo.contains_key(&1));
        assert_eq!(host.quests.get(&FormId(QC)).map(|q| q.stage()).unwrap_or(0), 0);
    }
}

/// The guest's pick of the trade as the engine carries it: the host is asked, and answers.
fn ask_to_trade(host: &mut Game, guest: &mut Game, stand_in: FormId) -> Reply {
    let at = shown(guest).iter().position(|i| *i == FormId(I_TRADE)).expect("the trade is offered");
    assert_eq!(guest.choose(at), Ok(FormId(I_TRADE)));
    assert!(guest.dialogue.as_ref().unwrap().line.is_none(), "nothing is said before the host answers");
    assert_eq!(std::mem::take(&mut guest.party.out), [Request::Refresh], "the host is asked");
    let reply = host.party_refresh(1, Some(stand_in), &items(&[]));
    guest.party_refresh_reply(reply.clone());
    reply
}

fn trade_opened(g: &Game) -> bool {
    g.events.iter().any(|e| matches!(e.kind, EventKind::MenuOpened { menu } if menu == menus::BARTER))
}

#[test]
fn a_guests_trade_is_refused_when_the_speaker_died_or_fights() {
    use fnv_game::awareness::State;
    // #10630: the guest's own game says the trade line, so the host's check of a pick never ran.
    let f = fixture_opts(Opts { trade: true, no_repair: true, ..Opts::default() });
    // Fighting whoever it is: the host's check reads the speaker's state, not its target.
    for state in [None, Some(State::Combat), Some(State::Alert), Some(State::Lost)] {
        let (mut host, stand_in) = host_with_guest(&f, 100.0);
        host.coop_game = true;
        let mut guest = talking(&f, &mut host, stand_in);
        guest.party.asks_first = true;
        match state {
            Some(s) => host.awareness.actors.entry(clerk()).or_default().state = s,
            None => host.extra.entry(clerk()).or_default().dead = true,
        }
        let reply = ask_to_trade(&mut host, &mut guest, stand_in);
        assert_eq!(reply.then, Then::Refused(Refusal::NoTalk), "{state:?}");
        assert!(host.party.talks.is_empty());
        assert!(guest.dialogue.is_none() && !trade_opened(&guest), "{state:?}: the talk closes and no barter opens");
        assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::NoTalk)));
        assert!(guest.party.out.is_empty(), "the host closed it: no Leave goes back");
    }
}

#[test]
fn a_guests_peaceful_trade_opens_once_the_host_answers() {
    for hello_flags in [0, info_flag::GOODBYE] {
        let f = fixture_opts(Opts { trade: true, no_repair: true, hello_flags, ..Opts::default() });
        for busy in [false, true] {
            let (mut host, stand_in) = host_with_guest(&f, 100.0);
            host.coop_game = true;
            let mut guest = talking(&f, &mut host, stand_in);
            guest.party.asks_first = true;
            let list = shown(&guest);
            // A host in a menu of its own never held a trade.
            host.menu = busy.then_some(menus::BARTER);
            let reply = ask_to_trade(&mut host, &mut guest, stand_in);
            assert_eq!(reply.then == Then::Refused(Refusal::HostBusy), busy);
            assert_eq!(guest.dialogue.as_ref().and_then(|c| c.line.as_ref()).map(|l| l.info), Some(FormId(I_TRADE)));
            for _ in 0..8 {
                if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
                    guest.skip_response();
                }
            }
            assert!(trade_opened(&guest) && !trade_opened(&host), "the barter opens on the guest's screen alone");
            assert_eq!(shown(&guest), list, "the choices are back");
            assert!(host.party.talks.contains_key(&1), "the talk goes on");
            assert!(guest.party.notice.is_none() && guest.party.out.is_empty());
        }
    }
}

#[test]
fn a_refresh_keeps_the_trade_added_beside_a_greetings_own_choices() {
    // Said once, the greeting is spent: a default guest's list is the topics, with the trade.
    let mut f = fixture_opts(Opts { trade: true, no_repair: true, hello_flags: info_flag::SAY_ONCE, ..Opts::default() });
    f.data.infos.get_mut(&FormId(I_HELLO)).unwrap().choices = vec![FormId(T_CHAT)];
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, stand_in, &[]));
    assert!(offered.contains(&FormId(I_CHAT)) && offered.contains(&FormId(I_TRADE)), "{offered:?}");
    assert_eq!(choices(&host.party_refresh(1, Some(stand_in), &items(&[]))), offered);
}

#[test]
fn a_trade_through_an_activator_or_with_an_older_host_is_said_at_once() {
    let f = fixture_opts(Opts { trade: true, no_repair: true, intercom: true, ..Opts::default() });
    for asks_first in [true, false] {
        let (mut host, stand_in) = host_with_guest(&f, 100.0);
        let mut guest = talking(&f, &mut host, stand_in);
        guest.party.asks_first = asks_first;
        if asks_first {
            guest.dialogue.as_mut().unwrap().through = Some(FormId(TACT_REF));
        }
        let at = shown(&guest).iter().position(|i| *i == FormId(I_TRADE)).unwrap();
        guest.choose(at).unwrap();
        assert!(guest.party.out.is_empty(), "nothing is asked: {:?}", guest.party.out);
        assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.as_ref().is_some_and(|l| l.info == FormId(I_TRADE))));
    }
}

#[test]
fn combat_restores_only_the_guests_unanswered_say_once_offer() {
    // The greeting itself takes a key and pays. Enough keys remain to do both again.
    let exchange = [item_call(REMOVE_ITEM, 2, 1), item_call(ADD_ITEM, 3, 5)].concat();
    let hello = unit(0, &exchange, &[], &[FormId::PLAYER_REF.0, KEY, CASH]);
    let opts = Opts { hello_flags: info_flag::SAY_ONCE, no_repair: true, ..Opts::default() };
    let mut f = fixture_with_ends(opts, hello, unit(0, &[], &[], &[]));
    f.data.infos.get_mut(&FormId(I_HELLO)).unwrap().choices = vec![FormId(T_DELIVER)];
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.coop_game = true;
    let first = open(&mut host, guest, &[(KEY, 3)]);
    assert_eq!(choices(&first), [FormId(I_DELIVER)]);
    assert_eq!(first.items, [(FormId(KEY), -1), (FormId(CASH), 5)]);
    let carried = [(KEY, 2), (CASH, 5)];
    assert!(host.said_once(FormId(I_HELLO)));
    host.party_echo_tick();
    assert!(host.speech.iter().any(|s| s.info == FormId(I_HELLO)));

    // Another speaker has since changed the game's last line.
    let other = host.world.place(FormId(CLERK), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
    assert_eq!(host.start_script_dialogue(other, Some(FormId(T_CHAT))), Ok(FormId(I_CHAT)));
    host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
    let refused = host.party_pick(1, Some(guest), &items(&carried), 0, FormId(I_DELIVER));
    assert_eq!(refused.then, Then::Refused(Refusal::NoTalk));
    assert_eq!(host.dialogue.as_ref().unwrap().actor, other);
    assert!(!host.speech.iter().any(|s| s.speaker == clerk()));
    assert_eq!(stage(&host), 0);
    host.stop_combat(clerk());
    let resumed = open(&mut host, guest, &carried);
    assert_eq!(choices(&resumed), [FormId(I_DELIVER)]);
    assert_eq!([first.items, refused.items, resumed.items].concat(), [(FormId(KEY), -1), (FormId(CASH), 5)]);
    assert!(resumed.lines.is_empty(), "only the unanswered choices come back");

    // A second interruption leaves the question recoverable, but a missing key
    // must still hide the answer. A voluntary Leave ends the offer for good.
    host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
    assert!(host.party_leave(1));
    assert!(host.said_once(FormId(I_HELLO)), "the completed line stays spent");
    host.stop_combat(clerk());
    assert_eq!(open(&mut host, guest, &[(CASH, 5)]).then, Then::Refused(Refusal::NothingToSay));
    assert_eq!(choices(&open(&mut host, guest, &carried)), [FormId(I_DELIVER)]);
    assert!(host.party_leave(1));
    assert_eq!(open(&mut host, guest, &carried).then, Then::Refused(Refusal::NothingToSay));
}

#[test]
fn a_scripted_handoff_checks_the_actor_now_offering_the_choices() {
    // player.StartConversation ClerkREF, from the first speaker's closing line.
    let call = [le16(0x1C), le16(1), st(0x1056, &[le16(1), vec![b'r'], le16(2)].concat())].concat();
    let handoff = unit(0, &call, &[], &[FormId::PLAYER_REF.0, CLERK_REF]);
    let opts = Opts { farewell: true, companion: true, ..Opts::default() };
    let mut f = fixture_with_ends(opts, unit(0, &[], &[], &[]), handoff);
    let delivery = f.data.infos.get_mut(&FormId(I_DELIVER)).unwrap();
    delivery.begin = delivery.end.take();
    for clerk_fights in [true, false] {
        let (mut host, guest, _) = host_with_two_guests(&f);
        host.coop_game = true;
        let first = host.world.place(FormId(CLERK), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
        let carried = items(&[(KEY, 1)]);
        let r = host.party_open_topic(1, Some(guest), &carried, first, Some(FormId(T_FAREWELL)));
        let at = choices(&r).iter().position(|&i| i == FormId(I_DELIVER)).unwrap();
        assert_eq!(host.party.talks[&1].conv.actor, clerk());
        let hire = FormId(I_HIRE);
        let lead = host.party_led_to(HIRER, clerk(), hire);
        let fighting = if clerk_fights { clerk() } else { first };
        host.awareness.actors.entry(fighting).or_default().state = fnv_game::awareness::State::Combat;
        let reply = host.party_pick(1, Some(guest), &carried, at, FormId(I_DELIVER));
        if clerk_fights {
            assert_eq!(reply.then, Then::Refused(Refusal::NoTalk));
            assert!(reply.items.is_empty() && reply.lines.is_empty());
            assert_eq!(stage(&host), 0);
            host.stop_combat(clerk());
            assert!(host.coop_companion_line(HIRER, clerk(), hire).is_err(), "the late hire is refused too");
        } else {
            assert_eq!(reply.lines, [(FormId(T_DELIVER), FormId(I_DELIVER))]);
            assert_eq!(stage(&host), 10);
        }
        assert_eq!(lead, Some(hire), "the new speaker owns the hire offer");
    }
}

#[test]
fn a_refused_pick_keeps_only_a_still_valid_player_greeting_pending() {
    use fnv_game::package::{PackageCheck, PackageDef, PackageType, Target, TargetKind};
    let package = FormId(0xB01);
    for invalidated in [false, true] {
        let mut f = fixture();
        let target = Target { kind: TargetKind::Reference(Some(FormId::PLAYER_REF)), count_distance: 100 };
        let conditions = stage_zero();
        f.data.package_defs.insert(package, PackageDef { ty: PackageType::Dialogue, target: Some(target), conditions, ..Default::default() });
        f.data.actors.get_mut(&FormId(CLERK)).unwrap().packages = vec![package];
        let (mut host, guest) = host_with_guest(&f, 100.0);
        host.coop_game = true;
        host.cfg.package_interval = Some(10.0);
        assert_eq!(host.evaluate_package(clerk()), Some(package));
        let r = open(&mut host, guest, &[]);
        if invalidated {
            assert!(host.set_stage(FormId(QC), 10));
        }
        host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
        assert_eq!(pick_chat(&mut host, guest, &r).then, Then::Refused(Refusal::NoTalk));
        let e = &host.extra[&clerk()];
        if invalidated {
            assert_eq!(e.current_package, None, "the story has moved on");
            assert!(!host.talk_just_cut(clerk()));
        } else {
            assert_eq!((e.current_package, e.talked_package, e.package_goal_met), (Some(package), None, false));
            assert!(host.talk_just_cut(clerk()));
            assert!(host.cut_talk_waits(clerk()));
            assert_eq!(host.check_package(clerk(), package), PackageCheck::Valid);
            host.stop_combat(clerk());
            assert!(choices(&open(&mut host, guest, &[])).contains(&FormId(I_CHAT)));
            assert!(host.party_leave(1));
            assert!(!host.talk_just_cut(clerk()));
            assert_eq!(host.check_package(clerk(), package), PackageCheck::Talked);
        }
    }
}

#[test]
fn a_guest_talks_to_an_npc_the_host_runs_and_picks_what_the_host_offers() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))], "the greeting is said");
    // A guest that carries nothing is offered the chat, the farewell, and not the delivery.
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_CHAT)) && offered.contains(&FormId(I_BYE)), "{offered:?}");
    assert!(!offered.contains(&FormId(I_DELIVER)));
    assert!(host.dialogue.is_none(), "the host's own screen is not in a conversation");
    assert!(host.party.talks.contains_key(&1));
    // It picks the chat; the host says it and offers the list again.
    let at = offered.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    assert!(matches!(r.then, Then::Choices { .. }) && r.items.is_empty());
    // Goodbye ends it.
    let bye = choices(&r).iter().position(|i| *i == FormId(I_BYE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), bye, FormId(I_BYE));
    assert_eq!(r.then, Then::Ended);
    assert!(host.party.talks.is_empty() && host.dialogue.is_none());
}

/// A perk taught by a line belongs to whoever asked: the other player of the co-op game can
/// learn it too, and each of them once. In a game alone a lesson given is over.
#[test]
fn each_player_can_have_a_lesson_the_other_had_first() {
    use fnv_game::coop_party::Traits;
    let f = fixture_opts(Opts { lessons: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.coop_game = true;
    host.party.traits.insert(1, Traits::default());
    let lessons = [(I_MOVE, MOVE_PERK), (I_CHARGE, CHARGE_PERK)];
    let offers = |g: &mut Game, i: u32| g.can_say(clerk(), Some(FormId::PLAYER_REF), FormId(i));
    let carried = [(KEY, 1)];
    for (line, perk) in lessons {
        let r = open(&mut host, guest, &carried);
        let at = choices(&r).iter().position(|i| *i == FormId(line)).expect("the guest is offered the lesson");
        let r = host.party_pick(1, Some(guest), &items(&carried), at, FormId(line));
        assert!(host.party.traits[&1].perks.contains_key(&FormId(perk)) && !host.player.perks.contains_key(&FormId(perk)));
        assert!(!choices(&r).contains(&FormId(line)), "the guest has learned it");
        host.party.talks.clear();
    }
    // The host's own turn: its other conditions still hold (the second asks for the key).
    assert!(offers(&mut host, I_MOVE) && !offers(&mut host, I_CHARGE));
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    assert!(offers(&mut host, I_CHARGE));
    // Not in a game alone: the line said, and the variable set, hold it back as in the original.
    host.coop_game = false;
    assert!(!offers(&mut host, I_MOVE) && !offers(&mut host, I_CHARGE));
    host.coop_game = true;
    for (line, perk) in lessons {
        host.player.perks.insert(FormId(perk), 1);
        assert!(!offers(&mut host, line), "learned: the line is over, as in a game alone");
    }
}

/// Mods put experience and a condition on a lesson (Ranger Andy's in YUPTTW and Brave New
/// World): it is one all the same. Script XP is every player's, so it comes once.
#[test]
fn a_lesson_with_experience_is_open_to_each_and_pays_once() {
    let f = fixture_opts(Opts { lessons: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.coop_game = true;
    host.party.traits.insert(1, fnv_game::coop_party::Traits::default());
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_MODDED)).expect("the guest is offered the lesson");
    let before = host.player.xp;
    host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_MODDED));
    host.party.talks.clear();
    assert!(host.party.traits[&1].perks.contains_key(&FormId(MODDED_PERK)));
    assert!(!host.player.perks.contains_key(&FormId(MODDED_PERK)), "each asks for it");
    let xp = host.player.xp;
    assert_eq!(xp - before, 30.0, "the first lesson pays");
    // The host picks it in a talk of its own.
    let said = |g: &mut Game| {
        for _ in 0..8 {
            if g.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
                g.skip_response();
            }
        }
    };
    host.start_dialogue(clerk(), None).unwrap();
    said(&mut host);
    let at = shown(&host).iter().position(|i| *i == FormId(I_MODDED)).expect("and the host after it");
    host.choose(at).unwrap();
    // Somebody else speaks before the lesson's end script runs.
    host.run_info(FormId(I_CHAT), None, true).unwrap();
    said(&mut host);
    assert!(host.player.perks.contains_key(&FormId(MODDED_PERK)));
    assert_eq!(host.player.xp, xp, "the XP came with the first lesson");
    assert!(!shown(&host).contains(&FormId(I_MODDED)), "learned: the line is over");
}

/// The world cuts the first lesson off before its end script: nobody was paid or taught, so
/// the next one pays.
#[test]
fn a_lesson_cut_short_pays_the_next_time() {
    let f = fixture_opts(Opts { lessons: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.coop_game = true;
    host.party.traits.insert(1, fnv_game::coop_party::Traits::default());
    let ask = |g: &mut Game| {
        g.start_dialogue(clerk(), None).unwrap();
        for _ in 0..8 {
            if g.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
                g.skip_response();
            }
        }
        let at = shown(g).iter().position(|i| *i == FormId(I_MODDED)).expect("the lesson is offered");
        g.choose(at).unwrap();
    };
    let before = host.player.xp;
    ask(&mut host);
    assert!(host.break_off_dialogue());
    assert_eq!((host.player.xp, host.player.perks.contains_key(&FormId(MODDED_PERK))), (before, false));
    ask(&mut host);
    host.skip_response();
    assert!(host.player.perks.contains_key(&FormId(MODDED_PERK)));
    assert_eq!(host.player.xp - before, 30.0);
    host.end_dialogue();
    // The guest's own lesson after it, cut or not, pays nothing more.
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_MODDED)).unwrap();
    host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_MODDED));
    assert!(host.party.traits[&1].perks.contains_key(&FormId(MODDED_PERK)));
    assert_eq!(host.player.xp - before, 30.0);
}

/// A said-once line that also pays is a reward, not a lesson: it stays one for the world.
#[test]
fn a_prize_with_a_perk_is_still_given_once() {
    let f = fixture_opts(Opts { lessons: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.coop_game = true;
    host.party.traits.insert(1, fnv_game::coop_party::Traits::default());
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_PRIZE)).unwrap();
    host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_PRIZE));
    assert!(!host.player.perks.contains_key(&FormId(MOVE_PERK)));
    host.start_dialogue(clerk(), None).unwrap();
    for _ in 0..8 {
        if host.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            host.skip_response();
        }
    }
    let offered = shown(&host);
    assert!(offered.contains(&FormId(I_CHAT)) && !offered.contains(&FormId(I_PRIZE)), "{offered:?}");
    assert!(offered.contains(&FormId(I_MOVE)), "the lesson next to it stays open: {offered:?}");
}

#[test]
fn the_delivery_line_resumes_its_own_rewards_after_the_stage_script() {
    use fnv_game::actor_values::KARMA;
    use fnv_game::coop_joint::{ClaimedStage, Source};
    use fnv_game::coop_party::{TraitChange, Traits};
    let f = fixture_opts(Opts { delivery_rewards: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.party.traits.insert(1, Traits { stats: BTreeMap::from([(KARMA, 995.0)]), ..Default::default() });
    let r = open(&mut host, guest, &[(KEY, 1)]);
    let at = choices(&r).iter().position(|&i| i == FormId(I_DELIVER)).unwrap();
    host.party_pick(1, Some(guest), &items(&[(KEY, 1)]), at, FormId(I_DELIVER));
    let line = Some(Source::Line { info: FormId(I_DELIVER), end: true });
    let stage = Some(Source::Stage { quest: FormId(QC), stage: 10 });
    assert_eq!(host.quests[&FormId(QC)].stage(), 10);
    assert_eq!(host.party.traits[&1].stats[&KARMA], 994.0);
    assert!(!host.player.perks.contains_key(&FormId(DELIVERY_PERK)));
    assert_eq!(
        host.party.changed,
        vec![
            (1, TraitChange { karma: 2.0, source: line, perks: vec![(FormId(DELIVERY_PERK), 1)], ..Default::default() }),
            (1, TraitChange { karma: -10.0, source: stage, ..Default::default() }),
            (1, TraitChange { karma: 7.0, source: line, ..Default::default() }),
        ]
    );

    let mut home = game(&f, false);
    let initial = home.change_karma(0.0, "a reading");
    home.change_karma(995.0 - initial, "starting karma");
    home.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    for (_, change) in &host.party.changed {
        home.party_apply_traits(change);
    }
    assert_eq!(home.change_karma(0.0, "live"), 994.0);
    for source in [line, stage] {
        assert!(home.player.claims.live.iter().any(|a| Some(a.source) == source && a.karma));
    }
    home.player.claims.stages.insert(FormId(QC), vec![ClaimedStage { stage: 10, line: Some((FormId(I_DELIVER), true)) }]);
    home.replay_claims();
    assert_eq!(home.quests[&FormId(QC)].stage(), 10);
    assert_eq!(home.change_karma(0.0, "after replay"), 994.0);
    assert_eq!(home.player.perks.get(&FormId(DELIVERY_PERK)), Some(&1));
    assert!(home.player.claims.paid.is_empty());
}

#[test]
fn a_key_item_is_taken_from_the_guest_that_holds_it_and_the_host_keeps_its_own() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    host.coop_rewards.on = true;
    let r = open(&mut host, guest, &[(KEY, 1)]);
    let offered = choices(&r);
    let at = offered.iter().position(|i| *i == FormId(I_DELIVER)).expect("a guest with the key is offered the delivery");
    let r = host.party_pick(1, Some(guest), &items(&[(KEY, 1)]), at, FormId(I_DELIVER));
    // The key goes from the guest and the caps come to it; nothing of the host's moves.
    let mut change = r.items.clone();
    change.sort();
    assert_eq!(change, vec![(FormId(KEY), -1), (FormId(CASH), 50)]);
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1, "the host still has its key");
    assert_eq!(count(&mut host, FormId::PLAYER_REF, CASH), 0, "the reward is not the host's");
    // The quest moved on in the host's world, which is what the quest sync carries to every player.
    assert_eq!(host.quests.get(&FormId(QC)).map(|q| q.stage()), Some(10));
    // The reward is the guest's alone: no hand-out for the party, nothing on the host's screen.
    assert!(host.coop_rewards.due(u64::MAX).is_empty(), "no caps held for a quest's completion");
    assert!(!host.events.iter().any(|e| matches!(e.kind, EventKind::ItemAdded { to: FormId::PLAYER_REF, .. } | EventKind::ItemRemoved { from: FormId::PLAYER_REF, .. })), "the host's HUD shows none of it");
    assert!(host.events.iter().any(|e| matches!(e.kind, EventKind::StageSet { stage: 10, .. })), "the stage is told as any stage is");
}

/// A guest gives a lent item back in its talk: the host's copy goes too, with the ordinary
/// line, and the other guests are asked for theirs. What the talk gives for it is lent to
/// that guest alone.
#[test]
fn a_lent_item_a_guest_gives_back_goes_from_the_host_too() {
    use fnv_game::coop_loans::{Loan, LoanNote};
    use fnv_game::coop_rewards::Outgoing;
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.coop_rewards.on = true;
    let key = Loan { item: FormId(KEY), count: 1, quest: Some(FormId(QC)) };
    // The host's own key beside the lent one.
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 2).unwrap();
    host.player.coop_loans.lent = vec![key];
    host.player.coop_lent = vec![key];
    let r = open(&mut host, guest, &[(KEY, 1)]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_DELIVER)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[(KEY, 1)]), at, FormId(I_DELIVER));
    let mut change = r.items.clone();
    change.sort();
    assert_eq!(change, vec![(FormId(KEY), -1), (FormId(CASH), 50)], "the guest's own change comes with its answer");
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1, "the lent key goes, the host's own stays");
    assert!(host.events.iter().any(|e| matches!(e.kind, EventKind::ItemRemoved { from: FormId::PLAYER_REF, item: FormId(KEY), count: 1, silent: false })));
    assert!(host.player.coop_loans.lent.is_empty());
    let cash = Loan { item: FormId(CASH), count: 50, quest: Some(FormId(QC)) };
    assert_eq!(host.player.coop_lent, vec![cash]);
    let told: Vec<LoanNote> = host.coop_rewards.outgoing().into_iter().map(|o| if let Outgoing::Loan(l) = o { l } else { panic!("no hand-out: {o:?}") }).collect();
    assert_eq!(told.iter().map(|l| (l.loan, l.lent, l.who)).collect::<Vec<_>>(), vec![(key, false, 1), (cash, true, 1)]);
    assert!(told[0].id != 0 && told[0].id != told[1].id);

    // The guest: its change settles its own loan, and the note is taken once.
    let mut mine = game(&f, true);
    mine.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    mine.player.coop_loans.lent = vec![key];
    mine.party_reply_late(&r);
    assert!(mine.player.coop_loans.lent.is_empty());
    assert_eq!(mine.player.coop_loans.back, vec![key], "its own world's replay leaves that one out");
    assert!(mine.coop_note_loan(told[1].id, cash) && !mine.coop_note_loan(told[1].id, cash));
    assert_eq!(mine.player.coop_loans.lent, vec![cash]);
    assert_eq!(mine.coop_take_back(900, Loan { count: 60, ..cash }), Ok(50));
}

#[test]
fn a_guest_without_the_key_is_not_offered_the_line_though_the_host_holds_one() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    let r = open(&mut host, guest, &[]);
    let offered = choices(&r);
    assert!(!offered.contains(&FormId(I_DELIVER)), "the host's key does not count for the guest");
    // Asking for it anyway (a made-up pick): not an offered entry.
    for index in 0..offered.len() + 1 {
        let r = host.party_pick(1, Some(guest), &items(&[]), index, FormId(I_DELIVER));
        assert_eq!(r.then, Then::Refused(Refusal::NotAvailable), "index {index}");
        assert!(r.items.is_empty() && r.lines.is_empty());
    }
    assert_eq!(host.quests.get(&FormId(QC)).map(|q| q.stage()).unwrap_or(0), 0, "nothing moved");
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1);
}

#[test]
fn a_line_that_the_guests_items_no_longer_allow_is_refused() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[(KEY, 1)]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_DELIVER)).unwrap();
    // The guest gave the key away between the list and the pick.
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_DELIVER));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
    assert!(r.items.is_empty());
    assert!(host.party.talks.contains_key(&1), "the talk goes on");
}

#[test]
fn the_host_refuses_a_talk_out_of_reach_and_a_guest_without_an_actor() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 5000.0);
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "5000 units away");
    assert_eq!(host.party_open(1, None, &items(&[]), clerk()).then, Then::Refused(Refusal::NoPlace), "no actor in this world and no pose heard: not 'out of reach'");
    assert!(host.party.talks.is_empty());
    // A talk that stretched too far on its way: ended on the next pick.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    host.world.get(guest).unwrap().pos = [9000.0, 0.0, 0.0];
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_eq!(r.then, Then::Refused(Refusal::OutOfReach));
    assert!(host.party.talks.is_empty(), "the talk is over");
}

#[test]
fn nobody_else_may_be_in_a_conversation_with_the_npc() {
    let f = fixture();
    // The host is talking to it.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.start_dialogue(clerk(), None).unwrap();
    assert!(host.dialogue.is_some());
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::Busy));
    assert!(host.dialogue.is_some(), "the host's own conversation is left as it was");
    // Another guest is talking to it.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    assert!(matches!(host.party_open(2, Some(guest), &items(&[]), clerk()).then, Then::Choices { .. }));
    assert_eq!(host.party_open(1, Some(guest), &items(&[]), clerk()).then, Then::Refused(Refusal::Busy));
    // It leaves; the NPC is free again.
    assert!(host.party_leave(2));
    assert!(matches!(host.party_open(1, Some(guest), &items(&[]), clerk()).then, Then::Choices { .. }));
    // A guest that opens the one it already talks to starts over.
    assert!(matches!(host.party_open(1, Some(guest), &items(&[]), clerk()).then, Then::Choices { .. }));
    // A pick with no talk open.
    assert_eq!(host.party_pick(3, Some(guest), &items(&[]), 0, FormId(I_CHAT)).then, Then::Refused(Refusal::NoTalk));
}

#[test]
fn the_hosts_pip_boy_after_its_own_talk_does_not_hold_a_guests_talk() {
    // #8167: the host talked to the NPC, left, and opened the Pip-Boy; the guest was
    // refused as Busy ("someone else is talking") until the Pip-Boy closed.
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.start_dialogue(clerk(), None).unwrap();
    assert!(host.end_dialogue());
    assert!(host.dialogue.is_none(), "the host's talk is over");
    for page in [menus::INVENTORY, menus::STATS, menus::MAP] {
        host.open_menu(page);
        assert!(!host.party_held(), "the Pip-Boy ({page}) holds no guest request");
        let mark = host.events.len();
        let r = open(&mut host, guest, &[]);
        assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))], "the greeting is said through under the host's Pip-Boy");
        let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
        let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
        assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))], "a pick runs too");
        assert!(matches!(r.then, Then::Choices { .. }));
        assert_eq!(host.menu, Some(page), "the host's Pip-Boy is still open on the same page");
        assert!(host.dialogue.is_none(), "the host's screen is not in a conversation");
        assert!(
            !host.events[mark..].iter().any(|e| matches!(e.kind, EventKind::MenuOpened { .. } | EventKind::MenuClosed { .. })),
            "setting the Pip-Boy aside opens and closes nothing for the host"
        );
        assert!(host.party_leave(1));
        host.close_menu();
    }
}

#[test]
fn a_message_box_a_line_shows_does_not_cut_a_guests_talk_short() {
    let f = fixture_opts(Opts { message_lines: true, submenu: true, ..Opts::default() });
    // Shown as a Goodbye line begins: its end script still runs.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_LEAVE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_LEAVE));
    assert_eq!((r.lines, r.then), (vec![(FormId(T_LEAVE), FormId(I_LEAVE))], Then::Ended));
    assert_eq!(host.quests.get(&FormId(QC)).map(|q| q.stage()), Some(10), "the line's end script ran");
    assert_eq!((host.menu, host.boxes.len()), (Some(menus::MESSAGE), 1), "the box is still up for the host to close");
    host.close_menu();
    assert_eq!((host.menu, host.boxes.len()), (None, 0));
    // Shown as a line ends: what follows the line is offered; the host's Pip-Boy is under the box.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    host.open_menu(menus::MAP);
    let at = choices(&r).iter().position(|i| *i == FormId(I_JOIN)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_JOIN));
    assert!(choices(&r).contains(&FormId(I_YES)), "the talk goes on");
    assert_eq!((host.menu, host.menu_under), (Some(menus::MESSAGE), Some(menus::MAP)));
    host.close_menu();
    assert_eq!(host.menu, Some(menus::MAP));
}

#[test]
fn a_host_in_another_menu_or_loading_is_busy_and_nobody_is_said_to_talk() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    // A talk is open before the host's menu opens.
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    host.open_menu(menus::SLEEP_WAIT);
    assert!(host.party_held());
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::HostBusy), "not Busy: nobody talks to the NPC");
    assert_eq!(host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT)).then, Then::Refused(Refusal::HostBusy));
    assert!(host.party.talks.contains_key(&1), "a held pick keeps the guest's talk");
    assert_eq!(host.menu, Some(menus::SLEEP_WAIT));
    host.close_menu();
    // Once it closes, the same pick runs.
    assert!(!host.party_held());
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    // A loading screen holds as a menu does.
    host.loading = true;
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::HostBusy));
    host.loading = false;
    // The refusal crosses the wire by its own code.
    assert_eq!(Refusal::from_code(Refusal::HostBusy.code()), Some(Refusal::HostBusy));
    assert_ne!(Refusal::HostBusy.code(), Refusal::Busy.code());
}

#[test]
fn a_guest_told_the_host_is_busy_keeps_its_talk_and_may_ask_again() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    let before = shown(&guest);
    let at = before.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    guest.choose(at).unwrap();
    guest.party_reply(Reply::refused(Refusal::HostBusy));
    assert_eq!(shown(&guest), before, "the choices are back, none left out");
    assert!(guest.party.guest.is_some(), "the talk is still open");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::HostBusy)));
    // An opening the host is too busy for leaves the guest free, told why.
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(Reply::refused(Refusal::HostBusy));
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none());
    assert_eq!(guest.party.refused, Some(Refusal::HostBusy));
}

#[test]
fn the_guests_game_says_the_hosts_lines_asks_for_its_picks_and_takes_the_items() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    // E on the clerk: a request goes out and nothing opens yet.
    assert_eq!(guest.start_dialogue(clerk(), None), Ok(FormId(0)));
    assert!(guest.dialogue.is_none());
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: None }]);
    guest.party.out.clear();
    // The host's answer opens it; the greeting is said here, and run by no script here.
    let r = open(&mut host, stand_in, &[(KEY, 1)]);
    guest.party_reply(r.clone());
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.as_ref().is_some_and(|l| l.info == FormId(I_HELLO))));
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    let shown: Vec<FormId> = guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert_eq!(shown, choices(&r), "the host's choices, not this game's own");
    // It picks the delivery: a request, the list is held until the answer.
    let at = shown.iter().position(|i| *i == FormId(I_DELIVER)).unwrap();
    later(&mut guest);
    guest.choose(at).unwrap();
    assert_eq!(guest.party.out, vec![Request::Pick { index: at, info: FormId(I_DELIVER) }]);
    assert!(guest.dialogue.as_ref().unwrap().choices.is_empty());
    assert!(guest.choose(0).is_err(), "nothing is picked while the host answers");
    // The host's answer: the line is said, the key leaves this guest and the caps come to it.
    let r = host.party_pick(1, Some(stand_in), &items(&[(KEY, 1)]), at, FormId(I_DELIVER));
    guest.party_reply(r);
    assert_eq!(count(&mut guest, FormId::PLAYER_REF, KEY), 0);
    assert_eq!(count(&mut guest, FormId::PLAYER_REF, CASH), 50);
    assert_eq!(guest.quests.get(&FormId(QC)).map(|q| q.stage()).unwrap_or(0), 0, "this game's own quests are not touched: the host's world has them");
    // Leaving the talk tells the host.
    guest.party.out.clear();
    guest.end_dialogue();
    assert_eq!(guest.party.out, vec![Request::Leave]);
}

/// Issue #10854: someone kills the NPC while this guest's game says the host's line. The rest
/// of the line and the host's choices are not shown, and the host is told the talk is over.
#[test]
fn a_guests_talk_closes_when_its_speaker_is_killed_mid_line() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.coop_game = true;
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(open(&mut host, stand_in, &[]));
    guest.party.out.clear();
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()));
    guest.extra.entry(clerk()).or_default().dead = true;
    guest.tick();
    assert!(guest.dialogue.is_none(), "closed at once");
    assert_eq!(guest.party.out, vec![Request::Leave]);
    assert!(!guest.events.iter().any(|e| matches!(e.kind, EventKind::ChoicesOffered { .. })), "nothing offered by a dead speaker");
    assert!(!guest.events.iter().any(|e| matches!(e.kind, EventKind::ResultScript { on: Some(a), .. } if a == clerk())), "the host ran the line's scripts");
}

/// A line of this guest's own game (a trade) in such a talk: its end script runs once and the
/// host's choices do not come back.
#[test]
fn a_guests_own_trade_line_ends_once_when_its_speaker_is_killed() {
    let f = fixture_with(0, true);
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    guest.coop_game = true;
    let at = shown(&guest).iter().position(|i| *i == FormId(I_TRADE)).unwrap();
    guest.choose(at).unwrap();
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()));
    let ends = |g: &Game| g.barter_requests.len();
    assert_eq!(ends(&guest), 0);
    guest.extra.entry(clerk()).or_default().dead = true;
    guest.tick();
    assert!(guest.dialogue.is_none());
    guest.frames(60);
    assert_eq!(ends(&guest), 1, "the end script ran once");
}

/// The host runs a talk's scripts before the guest hears its lines: one whose script killed
/// the speaker is still said here to its end.
#[test]
fn a_guest_hears_out_a_line_whose_script_killed_the_speaker_on_the_host() {
    let f = fixture_opts(Opts { hello_kills: true, no_repair: true, ..Opts::default() });
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.coop_game = true;
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    let r = open(&mut host, stand_in, &[]);
    assert!(host.is_dead(clerk()));
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))]);
    guest.party_reply(r);
    guest.extra.entry(clerk()).or_default().dead = true;
    guest.tick();
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()), "the line goes on");
    guest.skip_response();
    assert!(guest.dialogue.is_none());
}

#[test]
fn without_party_mode_a_guest_gets_no_talk_where_only_a_way_out_is_left() {
    // A clerk with nothing for a guest: no Talk, and no conversation opens.
    let f = fixture_opts(Opts { no_repair: true, ..Opts::default() });
    let mut guest = game(&f, true);
    assert!(!guest.guest_can_talk(clerk()));
    assert!(guest.start_dialogue(clerk(), None).is_err());
    assert!(guest.dialogue.is_none());
    // A farewell alone must not open a guest conversation [design, #7757].
    let f = fixture_opts(Opts { farewell: true, no_repair: true, ..Opts::default() });
    let mut guest = game(&f, true);
    assert!(!guest.guest_can_talk(clerk()));
    assert!(guest.start_dialogue(clerk(), None).is_err());
    assert!(guest.dialogue.is_none() && guest.party.out.is_empty());
    // The host's own conversation is not changed.
    let mut host = game(&f, false);
    assert!(host.start_dialogue(clerk(), None).is_ok() && host.dialogue.is_some());
}

#[test]
fn without_party_mode_a_vendor_keeps_talk_and_its_trade_beside_its_own_farewell() {
    let f = fixture_opts(Opts { trade: true, farewell: true, no_repair: true, ..Opts::default() });
    let mut guest = game(&f, true);
    assert!(guest.guest_can_talk(clerk()));
    assert!(guest.start_dialogue(clerk(), None).is_ok());
    let offered: Vec<FormId> = guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_FAREWELL)), "{offered:?}");
    assert!(!offered.contains(&FormId(I_CHAT)) && !offered.contains(&FormId(I_DELIVER)), "{offered:?}");
}

#[test]
fn with_party_mode_on_a_guest_is_offered_the_hosts_talk_with_nothing_of_its_own() {
    // Party mode: the host's world runs the talk, quest topics included, so a clerk with
    // nothing for a default guest still talks to a party guest.
    let f = fixture_opts(Opts { farewell: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, guest, &[]));
    assert!(offered.contains(&FormId(I_CHAT)), "{offered:?}");
    // On the guest's side E asks the host, as ever.
    let mut party_guest = game(&f, true);
    party_guest.party.remote = true;
    assert_eq!(party_guest.start_dialogue(clerk(), None), Ok(FormId(0)));
    assert_eq!(party_guest.party.out, vec![Request::Open { actor: clerk(), topic: None }]);
}

#[test]
fn a_pick_the_host_refuses_leaves_the_guests_choices_as_they_were() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(open(&mut host, stand_in, &[]));
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    let shown = |g: &Game| -> Vec<FormId> { g.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect() };
    let before = shown(&guest);
    let at = before.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    later(&mut guest);
    guest.choose(at).unwrap();
    assert!(shown(&guest).is_empty(), "the list is held while the host answers");
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(shown(&guest), before, "the guest is not left in a talk with no lines");
    assert!(guest.party.guest.is_some(), "the talk is still open");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::Busy)), "the player is told why nothing happened");
    // A pick the host does take is answered as always.
    later(&mut guest);
    guest.choose(at).unwrap();
    let r = host.party_pick(1, Some(stand_in), &items(&[]), at, FormId(I_CHAT));
    guest.party_reply(r);
    assert!(guest.dialogue.is_some());
}

/// A repair line is offered to a Party mode guest, as without Party mode, and opens the menu on
/// the guest's screen: its own game says it, the host is not asked, and refuses if it is.
#[test]
fn a_repair_line_is_offered_to_a_guest_and_opens_on_its_own_screen() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    assert!(!host.party_host_only().contains(&FormId(I_REPAIR)) && !host.party_host_only().contains(&FormId(I_CHAT)));
    let r = open(&mut host, stand_in, &[]);
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_CHAT)), "{offered:?}");
    let at = offered.iter().position(|i| *i == FormId(I_REPAIR)).unwrap_or_else(|| panic!("no repair in {offered:?}"));
    // Asked of the host anyway, it is refused and nothing opens on the host's screen.
    let refused = host.party_pick(1, Some(stand_in), &items(&[]), at, FormId(I_REPAIR));
    assert_eq!(refused.then, Then::Refused(Refusal::NotAvailable));
    assert!(host.repair_requests.is_empty());
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(r);
    for _ in 0..8 {
        guest.skip_response();
    }
    later(&mut guest);
    guest.party.out.clear();
    let at = guest.dialogue_choices().iter().position(|c| c.info == FormId(I_REPAIR)).expect("shown to the guest");
    guest.choose(at).unwrap();
    for _ in 0..8 {
        guest.skip_response();
    }
    assert_eq!(guest.repair_requests.len(), 1, "the guest's own repair menu");
    assert!(guest.party.out.iter().all(|r| !matches!(r, Request::Pick { .. })), "{:?}", guest.party.out);
}

#[test]
fn a_refused_opening_leaves_the_guest_free_and_says_why() {
    let f = fixture();
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    assert!(guest.start_dialogue(clerk(), None).is_err(), "one request at a time");
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none());
    assert_eq!(guest.party.refused, Some(Refusal::Busy));
    // Free to ask again (a moment later: one request each MIN_GAP).
    assert!(guest.start_dialogue(clerk(), None).is_err(), "asked again at once");
    later(&mut guest);
    assert!(guest.start_dialogue(clerk(), None).is_ok());
}

/// #7518: a script's force greet of a Party mode guest (StartConversation, a story's
/// opening talk such as Old World Blues' Think Tank) is asked of the host with its topic, and
/// the host's world says that topic's line to the guest.
#[test]
fn a_party_guests_script_force_greet_is_asked_of_the_host_with_its_topic() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    assert_eq!(guest.force_greet(clerk(), Some(FormId(T_CHAT))), Ok(FormId(0)));
    assert!(guest.dialogue.is_none(), "nothing opens before the host answers");
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: Some(FormId(T_CHAT)) }]);
    assert!(guest.force_greet(clerk(), Some(FormId(T_CHAT))).is_err(), "one request at a time: a script that asks again waits");
    // The host runs the script's topic, not the greeting.
    let r = host.party_open_topic(1, Some(stand_in), &items(&[]), clerk(), Some(FormId(T_CHAT)));
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    guest.events.clear();
    guest.party_reply(r);
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.as_ref().is_some_and(|l| l.info == FormId(I_CHAT))));
    assert!(guest.events.iter().any(|e| matches!(e.kind, EventKind::DialogueStarted { actor, topic } if actor == clerk() && topic == FormId(T_CHAT))));
    // A force greet with no topic (the greeting) goes as the player's own open does.
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.force_greet(clerk(), None).unwrap();
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: None }]);
}

/// #7518: the host's refusal of a script's force greet is not put on the guest's screen (the
/// player asked for nothing; the script asks again), and the guest is free to ask again.
#[test]
fn a_refused_force_greet_is_not_told_on_the_guests_screen() {
    let f = fixture();
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.force_greet(clerk(), None).unwrap();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert!(guest.dialogue.is_none() && guest.party.opening.is_none());
    assert_eq!(guest.party.refused, None, "not the player's own ask");
    // The player's own ask after it (a moment later: one request each MIN_GAP) is told as ever.
    later(&mut guest);
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(guest.party.refused, Some(Refusal::Busy));
}

/// #7518: without Party mode a guest's script force greet is refused (the host's game holds
/// that talk), and for a while E on the actor says to wait for the host instead of nothing.
#[test]
fn without_party_mode_a_guests_refused_force_greet_marks_the_talk_as_the_hosts() {
    let f = fixture();
    let mut guest = game(&f, true);
    assert!(!guest.host_holds_talk(clerk()));
    let why = guest.force_greet(clerk(), None).unwrap_err();
    assert!(why.contains("the host's game holds this talk"), "{why}");
    assert!(guest.dialogue.is_none() && guest.party.out.is_empty(), "nothing opens, nothing is sent");
    assert!(guest.host_holds_talk(clerk()));
    // Forgotten a while after the script's last ask.
    guest.time += fnv_game::coop::HOST_TALK_HOLD + 1.0;
    assert!(!guest.host_holds_talk(clerk()));
    // The host's own game is not a guest's: its force greet opens as ever and marks nothing.
    let mut host = game(&f, false);
    assert!(host.force_greet(clerk(), None).is_ok() && host.dialogue.is_some());
    assert!(!host.host_holds_talk(clerk()));
}

#[test]
fn with_party_mode_off_a_guest_talks_as_it_always_did() {
    let f = fixture_opts(Opts { no_repair: true, ..Opts::default() });
    let mut guest = game(&f, true);
    assert!(!guest.party.remote);
    // No trade or game at this clerk: the guest has nothing to talk about, and no request goes out.
    assert!(guest.start_dialogue(clerk(), None).is_err());
    assert!(guest.party.out.is_empty() && guest.dialogue.is_none());
    // And the host alone is not changed: its own conversation opens as ever.
    let mut host = game(&f, false);
    assert!(host.start_dialogue(clerk(), None).is_ok() && host.dialogue.is_some());
}

#[test]
fn a_skill_check_reads_the_guest_that_told_its_skill_and_not_the_host() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    // Nothing told: the line is not offered (the host's own Speech is below 50).
    let r = open(&mut host, guest, &[]);
    assert!(!choices(&r).contains(&FormId(I_SPEECH)));
    // A guest whose Speech is 80 is offered it.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 80.0)], ..Default::default() });
    let r = open(&mut host, guest, &[]);
    assert!(choices(&r).contains(&FormId(I_SPEECH)), "the guest's Speech counts");
    // The host's own reading is untouched once the talk step is over.
    assert!(host.party.stats.is_none());
    // A guest that tells less is not offered it, and a pick of it is refused.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 20.0)], ..Default::default() });
    let r = open(&mut host, guest, &[]);
    assert!(!choices(&r).contains(&FormId(I_SPEECH)));
    let r = host.party_pick(1, Some(guest), &items(&[]), 0, FormId(I_SPEECH));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
}

#[test]
fn what_a_guest_tells_of_itself_is_kept_within_the_games_ranges() {
    let f = fixture();
    let (mut host, _) = host_with_guest(&f, 100.0);
    // Speech past 100, a number that is not one, a code that is not told, a perk the data lacks.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 900.0), (36, f32::NAN), (16, 5000.0), (23, -9999.0), (5, 0.0)], perks: vec![(FormId(0xDEAD), 1)], reps: vec![(FormId(0xDEAD), [5.0, 5.0])] });
    let t = &host.party.traits[&1];
    assert_eq!(t.stats.get(&(SPEECH as u16)), Some(&100.0));
    assert_eq!(t.stats.get(&23), Some(&-1000.0), "karma is kept within its range");
    assert_eq!(t.stats.get(&5), Some(&1.0), "S.P.E.C.I.A.L. is at least 1");
    assert!(!t.stats.contains_key(&36) && !t.stats.contains_key(&16));
    assert!(t.perks.is_empty() && t.reps.is_empty(), "a perk or reputation the data lacks is left out");
    let told = host.party_my_traits();
    assert!(told.stats.iter().any(|(c, _)| *c == SPEECH as u16));
}

#[test]
fn the_guests_heard_pose_counts_before_where_its_actor_was_left() {
    let f = fixture();
    // The actor was left far away (the AI moved it); the guest says it is beside the clerk.
    let (mut host, guest) = host_with_guest(&f, 9000.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "by its actor alone it is too far");
    host.party.spots.insert(1, (space, [at[0] + 100.0, at[1], at[2]]));
    let r = open(&mut host, guest, &[]);
    assert!(matches!(r.then, Then::Choices { .. }), "the heard pose, 100 units away, is within reach: {:?}", r.then);
    // A pose far away refuses even though the actor stands beside the clerk.
    let (mut host, guest) = host_with_guest(&f, 50.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    host.party.spots.insert(1, (space, [at[0] + 9000.0, at[1], at[2]]));
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach));
    // Without an actor, a heard pose is enough; in another space it is out of reach.
    let (mut host, _) = host_with_guest(&f, 50.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    host.party.spots.insert(1, (space, at));
    assert!(matches!(host.party_open(1, None, &items(&[]), clerk()).then, Then::Choices { .. }), "no actor needed when the pose is heard");
    host.party.spots.insert(1, (FormId(0x1234_5678), at));
    host.party.talks.clear();
    assert_eq!(host.party_open(1, None, &items(&[]), clerk()).then, Then::Refused(Refusal::OutOfReach), "another space");
}

#[test]
fn an_npc_a_script_walks_is_measured_where_it_is_drawn() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let (_, at) = host.space_pos(clerk()).unwrap();
    // The world's state still has the clerk where a script's MoveTo put it, far off; the
    // engine draws it walking beside the guest (playtest 2026-12-11, Benny at the Tops).
    host.world.get(clerk()).unwrap().pos = [at[0] + 5000.0, at[1], at[2]];
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "by the world's state alone it is too far");
    host.party.drawn.insert(clerk(), at);
    let r = open(&mut host, guest, &[]);
    assert!(matches!(r.then, Then::Choices { .. }), "drawn 100 units away: within reach: {:?}", r.then);
    // Drawn far off (the guest is not where it says): still refused.
    host.party.talks.clear();
    host.party.drawn.insert(clerk(), [at[0] + 5000.0, at[1], at[2]]);
    host.world.get(clerk()).unwrap().pos = at;
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "the drawn place counts first");
}

#[test]
fn a_drawn_npc_is_in_the_host_players_space_whatever_cell_the_world_state_keeps() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    // The engine draws the host's space even when the world's state has no place for the host
    // player and still keeps the clerk in a cell of another space (the AI walked it out of an
    // interior and has not said so yet).
    assert_eq!(host.space_pos(FormId::PLAYER_REF), None, "the world's state has no place for the host player");
    host.world.get(clerk()).unwrap().cell = Some(FormId(0x0000_0201));
    assert_ne!(host.space_pos(clerk()).map(|s| s.0), Some(space), "the world's state has it elsewhere");
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "by the world's state alone it is in another space");
    host.party.talks.clear();
    host.party.drawn_space = Some(space);
    host.party.drawn.insert(clerk(), at);
    let r = open(&mut host, guest, &[]);
    assert!(matches!(r.then, Then::Choices { .. }), "drawn beside the guest in the host's drawn space: within reach: {:?}", r.then);
}

#[test]
fn an_undrawn_follower_is_measured_where_it_is_simulated() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let (old, at) = host.space_pos(clerk()).unwrap();
    let space = FormId(0x1234_5678);
    host.party.spots.insert(1, (space, at));
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach));
    host.party.talks.clear();
    host.party.undrawn.insert(clerk(), (space, [at[0] + 100.0, at[1], at[2]]));
    let r = open(&mut host, guest, &[]);
    assert!(matches!(r.then, Then::Choices { .. }), "simulated beside the guest: {:?}", r.then);
    host.party.talks.clear();
    host.party.undrawn.insert(clerk(), (space, [at[0] + 500.0, at[1], at[2]]));
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach));
    host.party.talks.clear();
    host.party.undrawn.insert(clerk(), (old, at));
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach));
}

#[test]
fn a_guest_with_no_place_known_is_told_so_and_not_that_it_is_out_of_reach() {
    let f = fixture();
    let (mut host, _) = host_with_guest(&f, 50.0);
    // No actor given and no pose heard: NoPlace.
    let r = host.party_open(1, None, &items(&[]), clerk());
    assert_eq!(r.then, Then::Refused(Refusal::NoPlace));
    assert_ne!(Refusal::NoPlace, Refusal::OutOfReach);
    assert_eq!(Refusal::from_code(Refusal::NoPlace.code()), Some(Refusal::NoPlace));
    // An actor that is in the world but not placed in a cell has no place either.
    let ghost = host.world.place(FormId::PLAYER_BASE, None, [0.0; 3], [0.0; 3], 1).unwrap();
    assert_eq!(host.party_open(1, Some(ghost), &items(&[]), clerk()).then, Then::Refused(Refusal::NoPlace));
}

#[test]
fn an_npc_nothing_has_moved_is_where_the_plugin_placed_it() {
    let f = fixture();
    // Not materialised: no state of its own (a seated NPC on its furniture is like this).
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    assert!(g.world.peek(clerk()).is_none(), "nothing has touched the clerk");
    let (space, _) = g.space_pos(clerk()).expect("the plugin's placement is its place");
    assert_eq!(space, FormId(CELL));
}

#[test]
fn a_greeting_that_only_takes_leave_is_said_to_the_guest_and_ends_the_talk() {
    // The greeting has the Goodbye flag: the host's own talk would open no conversation,
    // and a guest heard "nothing to say" for it. It hears the line, and the talk is over.
    let f = fixture_opts(Opts { hello_flags: info_flag::GOODBYE, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))]);
    assert_eq!(r.then, Then::Ended);
    assert!(host.party.talks.is_empty() && host.dialogue.is_none());
}

#[test]
fn a_party_guest_keeps_the_trade_a_default_guest_has_when_the_hosts_greeting_takes_leave() {
    // The host's greeting only takes leave (a story the guest has no part in), and the NPC
    // trades. A guest without Party mode is offered the trade; Party mode must offer it too.
    let f = fixture_with(info_flag::GOODBYE, true);
    let mut default_guest = game(&f, true);
    assert!(default_guest.guest_lines().contains(&FormId(I_TRADE)));
    assert!(default_guest.start_dialogue(clerk(), None).is_ok(), "the default guest can trade");
    let default_offered: Vec<FormId> = default_guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(default_offered.contains(&FormId(I_TRADE)) && !default_offered.contains(&FormId(I_CHAT)) && !default_offered.contains(&FormId(I_DELIVER)), "{default_offered:?}");

    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_ne!(r.then, Then::Refused(Refusal::NothingToSay), "not nothing to say");
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))], "the greeting is said");
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_BYE)), "{offered:?}");
    assert!(host.dialogue.is_none(), "the host's own screen is not in a conversation");
    // The way out ends it.
    let bye = offered.iter().position(|i| *i == FormId(I_BYE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), bye, FormId(I_BYE));
    assert_eq!(r.then, Then::Ended);
    assert!(host.party.talks.is_empty() && host.dialogue.is_none());
}

#[test]
fn a_party_guest_gets_quest_topics_and_the_trade_together_and_a_default_guest_only_the_trade() {
    let f = fixture_with(0, true);
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, guest, &[(KEY, 1)]));
    for want in [I_DELIVER, I_CHAT, I_TRADE, I_BYE] {
        assert!(offered.contains(&FormId(want)), "{want:X} in {offered:X?}");
    }
    // The trade is still on offer after another line is picked.
    let at = offered.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[(KEY, 1)]), at, FormId(I_CHAT));
    assert!(choices(&r).contains(&FormId(I_TRADE)));
    // Without Party mode: the trade, no quest topics.
    let mut default_guest = game(&f, true);
    assert!(default_guest.start_dialogue(clerk(), None).is_ok());
    let default_offered: Vec<FormId> = default_guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(default_offered.contains(&FormId(I_TRADE)), "{default_offered:?}");
    assert!(!default_offered.contains(&FormId(I_CHAT)) && !default_offered.contains(&FormId(I_DELIVER)), "{default_offered:?}");
}

#[test]
fn the_hosts_goodbye_greeting_leaves_no_speech_on_the_host() {
    // The guest hears the greeting through the reply; the host's own game says nothing.
    let f = fixture_with(info_flag::GOODBYE, true);
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))]);
    assert!(host.speech.is_empty(), "no line left on the host: {:?}", host.speech.iter().map(|s| s.info).collect::<Vec<_>>());
}

#[test]
fn the_trade_is_not_added_inside_a_lines_own_choices_and_goodbye_stays_last() {
    let f = fixture_opts(Opts { trade: true, submenu: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, guest, &[]));
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_ASK)));
    assert_eq!(offered.last(), Some(&FormId(I_BYE)), "the way out is last: {offered:?}");
    let at = offered.iter().position(|i| *i == FormId(I_ASK)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_ASK));
    let inner = choices(&r);
    assert!(inner.contains(&FormId(I_YES)), "{inner:?}");
    assert!(!inner.contains(&FormId(I_TRADE)), "no trade inside the question: {inner:?}");
}

#[test]
fn an_npc_with_no_line_for_the_guest_still_trades_with_it() {
    // The greeting is for whoever carries the key; the guest does not, so the host's own
    // game has no greeting for it. Without Party mode the guest is offered the trade.
    let f = fixture_opts(Opts { trade: true, hello_needs_key: true, no_repair: true, ..Opts::default() });
    let mut default_guest = game(&f, true);
    assert!(default_guest.start_dialogue(clerk(), None).is_ok());
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_BYE)), "{offered:?}");
    assert!(!offered.contains(&FormId(I_CHAT)), "no quest topics without a greeting: {offered:?}");
    // An NPC with nothing to trade or repair still has nothing to say.
    let f = fixture_opts(Opts { hello_needs_key: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::NothingToSay));
}

#[test]
fn a_talking_activator_is_served_and_picked_through_where_the_guest_stands() {
    // An intercom speaks through a clerk who stands far from it: the guest stands at the
    // intercom, so the reach of a pick is the intercom's, not the clerk's.
    let f = fixture_opts(Opts { trade: true, intercom: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.get(FormId(TACT_REF)).unwrap().cell = Some(FormId(CELL));
    host.world.get(clerk()).unwrap().pos = [5000.0, 0.0, 0.0];
    let e = host.extra.entry(FormId(TACT_REF)).or_default();
    e.talking_actor = Some(clerk());
    e.talking_actor_set = true;
    assert_eq!(host.talker(FormId(TACT_REF)), (clerk(), Some(FormId(TACT_REF))));
    let r = host.party_open(1, Some(guest), &items(&[]), FormId(TACT_REF));
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_CHAT)), "{offered:?}");
    let at = offered.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_ne!(r.then, Then::Refused(Refusal::OutOfReach), "the clerk is far, the intercom is where the guest is");
    assert!(choices(&r).contains(&FormId(I_TRADE)), "the trade is still on offer after a pick");
}

/// Gives the intercom the clerk's voice in this game, as its script's OnLoad does, and puts
/// the clerk far from it.
fn wire_intercom(g: &mut Game) {
    g.world.get(FormId(TACT_REF)).unwrap().cell = Some(FormId(CELL));
    g.world.get(clerk()).unwrap().pos = [5000.0, 0.0, 0.0];
    let e = g.extra.entry(FormId(TACT_REF)).or_default();
    e.talking_actor = Some(clerk());
    e.talking_actor_set = true;
}

/// A guest's request names the actor that speaks through the activator, the only reference a
/// host takes (#9917). The host finds the activator the guest stands at; the guest's own
/// talk is held there; the host's screen shows nothing.
#[test]
fn a_guest_at_a_talking_activator_asks_for_its_far_speaker_and_gets_the_talk() {
    let f = fixture_opts(Opts { trade: true, intercom: true, ..Opts::default() });
    let mut guest = game(&f, true);
    guest.party.remote = true;
    wire_intercom(&mut guest);
    guest.start_dialogue(FormId(TACT_REF), None).unwrap();
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: None }], "the message is as it was");

    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    wire_intercom(&mut host);
    let r = host.party_open(1, Some(stand_in), &items(&[]), clerk());
    assert_ne!(r.then, Then::Refused(Refusal::OutOfReach), "the speaker is far, its intercom is not");
    assert!(choices(&r).contains(&FormId(I_CHAT)));
    assert_eq!(host.party.talks[&1].conv.through, Some(FormId(TACT_REF)));
    assert!(host.dialogue.is_none(), "nothing on the host's screen");

    guest.party_reply(r);
    assert_eq!(guest.dialogue.as_ref().map(|c| (c.actor, c.through)), Some((clerk(), Some(FormId(TACT_REF)))));
    assert_eq!(guest.dialogue_place(), Some(FormId(TACT_REF)), "looked at and heard at the intercom");
}

#[test]
fn the_host_hears_a_guests_greeting_and_reply_at_the_intercom() {
    let f = fixture_opts(Opts { intercom: true, ..Opts::default() });
    let (mut host, guest, other) = host_with_two_guests(&f);
    wire_intercom(&mut host);
    host.world.get(clerk()).unwrap().cell = Some(FormId(CELL + 1));
    let greeting = open(&mut host, guest, &[]);
    assert_eq!(host.party_open(2, Some(other), &items(&[]), clerk()).then, Then::Refused(Refusal::Busy));
    let at = choices(&greeting).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let hear = |host: &mut Game, info| {
        host.party_echo_tick();
        let said = host.speech.iter().find(|s| s.info == FormId(info)).unwrap();
        assert_eq!((said.speaker, said.target, said.place()), (clerk(), Some(guest), FormId(TACT_REF)));
        assert!(said.end_ran, "the echo must not run the line's result again");
    };
    hear(&mut host, I_HELLO);
    host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    hear(&mut host, I_CHAT);
}

#[test]
fn a_far_speaker_is_still_out_of_reach_away_from_its_activator() {
    let f = fixture_opts(Opts { trade: true, intercom: true, ..Opts::default() });
    let (mut host, stand_in) = host_with_guest(&f, 2000.0);
    wire_intercom(&mut host);
    assert_eq!(open(&mut host, stand_in, &[]).then, Then::Refused(Refusal::OutOfReach));
    // Beside an intercom that speaks for nobody.
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    wire_intercom(&mut host);
    host.extra.entry(FormId(TACT_REF)).or_default().talking_actor = None;
    assert_eq!(open(&mut host, stand_in, &[]).then, Then::Refused(Refusal::OutOfReach));
}

/// Ticks the host until no line is left on it (at most a minute of game time).
fn until_quiet(g: &mut Game) {
    for _ in 0..2000 {
        if g.speech.is_empty() {
            return;
        }
        g.tick();
    }
    panic!("a line never ended: {:?}", g.speech.iter().map(|s| s.info).collect::<Vec<_>>());
}

/// The host hears the NPC a guest talks to: its world says the reply's lines after the
/// answer, one after another, said to the guest's actor and run by no script again; a new
/// answer cuts the line of the one before; a guest that leaves lets the line end and drops
/// the rest [observed: in game, NVForever co-op, 2026-12-11: "host cant hear
/// NPCs when guest is talking to them"].
#[test]
fn the_hosts_world_says_a_guests_talk_for_the_others_to_hear() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert!(host.speech.is_empty(), "nothing is said during the answer's own run");
    host.party_echo_tick();
    let said: Vec<_> = host.speech.iter().map(|s| (s.speaker, s.target, s.info, s.end_ran, s.remote)).collect();
    assert_eq!(said, vec![(clerk(), Some(guest), FormId(I_HELLO), true, false)], "the greeting, to the guest's actor, its script already run");
    // Nothing more until it ends; then the queue is done.
    host.party_echo_tick();
    assert_eq!(host.speech.len(), 1);
    until_quiet(&mut host);
    host.party_echo_tick();
    assert!(host.speech.is_empty() && host.party.echo.is_empty());
    // A pick is said the same way.
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    host.party_echo_tick();
    assert_eq!(host.speech.iter().map(|s| s.info).collect::<Vec<_>>(), vec![FormId(I_CHAT)]);
    // The next answer comes before it ends: that line is cut, the new one said.
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert!(host.speech.is_empty(), "the line of the answer before is cut");
    host.party_echo_tick();
    assert_eq!(host.speech.len(), 1);
    // The guest leaves: the line ends as it would, nothing more is said.
    assert!(host.party_leave(1));
    until_quiet(&mut host);
    host.party_echo_tick();
    assert!(host.speech.is_empty() && host.party.echo.is_empty());
}

/// The guest of the talk says the NPC's lines itself, so the host world's copy of them is not
/// heard there a second time; another NPC's lines from the host still are.
#[test]
fn a_guest_does_not_hear_its_own_talk_from_the_host_a_second_time() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    assert_eq!(guest.start_dialogue(clerk(), None), Ok(FormId(0)));
    let r = open(&mut host, stand_in, &[]);
    host.party_echo_tick();
    // The host's line as the guest has it: to this player.
    let mut copy = host.speech[0].clone();
    copy.target = Some(FormId::PLAYER_REF);
    // Still waiting for the answer: the copy is not heard.
    guest.set_remote_speech(vec![copy.clone()], |_| false);
    assert!(guest.speech.iter().all(|s| !s.remote), "waiting to open: {:?}", guest.speech);
    guest.party_reply(r);
    guest.set_remote_speech(vec![copy.clone()], |_| false);
    assert!(guest.speech.iter().all(|s| !s.remote), "in the talk: {:?}", guest.speech);
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.as_ref().is_some_and(|l| l.info == FormId(I_HELLO))), "its own line goes on");
    // Said to another player, it is heard as any line of the host's world.
    let mut other = copy;
    other.target = Some(FormId(0xFE00_C002));
    guest.set_remote_speech(vec![other], |_| false);
    assert_eq!(guest.speech.iter().filter(|s| s.remote).count(), 1);
}

#[test]
fn a_line_the_host_cannot_say_now_leaves_the_list_and_the_rest_stays() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    let before = shown(&guest);
    let at = before.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    // A transient Busy refusal (e.g. incomplete item snapshot on the host) keeps every
    // choice on screen so the guest can retry.
    guest.choose(at).unwrap();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(shown(&guest), before, "Busy keeps the picked line retryable");
    assert!(guest.party.guest.is_some(), "the talk stays open");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::Busy)));
    // An unsayable refusal removes only that line and keeps the rest.
    later(&mut guest);
    guest.party.notice = None;
    guest.choose(at).unwrap();
    guest.party_reply(Reply::refused(Refusal::NotAvailable));
    let left: Vec<FormId> = before.iter().copied().filter(|i| *i != FormId(I_CHAT)).collect();
    assert_eq!(shown(&guest), left, "not offered again and again");
    assert!(guest.party.guest.is_some(), "the talk goes on");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::NotAvailable)));
}

#[test]
fn a_guests_goodbye_closes_the_talk_whatever_the_host_does() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let bye_at = |g: &Game| g.dialogue.as_ref().unwrap().choices.iter().position(|c| c.goodbye).expect("a way out is offered");
    // The host refuses it (busy loading, a menu open): the talk closes here, the host is told.
    let mut guest = talking(&f, &mut host, stand_in);
    let bye = bye_at(&guest);
    let info = guest.dialogue.as_ref().unwrap().choices[bye].info;
    guest.choose(bye).unwrap();
    assert_eq!(guest.party.out, vec![Request::Pick { index: bye, info }], "the host still hears the Goodbye, for its line and scripts");
    guest.party.out.clear();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none(), "closed");
    assert_eq!(guest.party.out, vec![Request::Leave]);
    assert_eq!(guest.party.notice, None, "nothing to explain: the player left");
    // The host does not answer: closed after GOODBYE_WAIT on the real clock.
    let mut guest = talking(&f, &mut host, stand_in);
    let bye = bye_at(&guest);
    guest.choose(bye).unwrap();
    guest.party.out.clear();
    guest.party.clock += GOODBYE_WAIT / 2.0;
    guest.party_tick();
    assert!(guest.dialogue.is_some(), "the host's farewell may still come");
    guest.party.clock += GOODBYE_WAIT;
    guest.party_tick();
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none(), "closed without the host");
    assert_eq!(guest.party.out, vec![Request::Leave]);
    // The host answers in time: its line is said, then the talk is over as always.
    let mut guest = talking(&f, &mut host, stand_in);
    let bye = bye_at(&guest);
    let info = guest.dialogue.as_ref().unwrap().choices[bye].info;
    guest.choose(bye).unwrap();
    let r = host.party_pick(1, Some(stand_in), &items(&[]), bye, info);
    guest.party_reply(r);
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    assert!(guest.dialogue.is_none(), "over after the farewell");
}

#[test]
fn clicks_while_the_host_answers_are_not_taken_and_a_paused_world_does_not_hold_the_wait() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    let at = shown(&guest).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    guest.choose(at).unwrap();
    // Fast clicks while the answer is out: none is taken or queued.
    for _ in 0..10 {
        assert!(guest.choose(0).is_err());
    }
    assert_eq!(guest.party.out.len(), 1, "one request, not eleven");
    // A refusal puts the list back; a click at once is still too soon.
    guest.party_reply(Reply::refused(Refusal::Busy));
    guest.party.clock += MIN_GAP / 2.0;
    assert!(guest.choose(at).is_err(), "within MIN_GAP");
    guest.party.clock += MIN_GAP;
    guest.party.out.clear();
    guest.choose(at).unwrap();
    // Every player is in a menu: the world (game time) stands still, the real clock does not.
    let game_time = guest.time;
    guest.party.clock += WAIT / 2.0;
    guest.party_tick();
    assert!(guest.dialogue.is_some(), "still waiting");
    guest.party.clock += WAIT;
    guest.party_tick();
    assert_eq!(guest.time, game_time);
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none(), "given up, not held forever");
    assert_eq!(guest.party.notice, Some(Notice::NoAnswer), "and the player is told");
    assert_eq!(guest.party.out.last(), Some(&Request::Leave));
    // The answer that comes late: its items are taken (the host's world made them), nothing opens.
    guest.party_reply_late(&Reply { lines: vec![(FormId(T_CHAT), FormId(I_CHAT))], then: Then::Ended, items: vec![(FormId(CASH), 5)] });
    assert_eq!(count(&mut guest, FormId::PLAYER_REF, CASH), 5);
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none());
    // Free to talk again; an unanswered opening times out on the real clock too, and a
    // stray refusal once no opening or talk is active raises no PickRefused notice.
    later(&mut guest);
    assert!(guest.start_dialogue(clerk(), None).is_ok());
    guest.party.notice = None;
    guest.party.clock += WAIT + 1.0;
    guest.party_tick();
    assert!(guest.party.opening.is_none());
    assert_eq!(guest.party.notice, Some(Notice::NoAnswer));
    guest.party.notice = None;
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(guest.party.notice, None);
}

// ---- a companion in Party mode (#7801) ----------------------------------------------------

/// The characters of the two guests (their stable IDs, `coop_companions::CharacterId`).
const HIRER: u64 = 0xA1;
const OTHER: u64 = 0xB2;

/// A host's world with the clerk a companion and two guests: guest 1 (character [`HIRER`])
/// beside the clerk, guest 2 (character [`OTHER`]) across the shop; both in the session,
/// so the host knows each one's stand-in.
fn host_with_two_guests(f: &Fixture) -> (Game<'_>, FormId, FormId) {
    let (mut g, hirer) = host_with_guest(f, 100.0);
    let other = g.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [-300.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    g.coop_actors.insert(other, "Other".into());
    g.coop_companions_tick(true, [(HIRER, hirer), (OTHER, other)].into_iter().collect());
    (g, hirer, other)
}

fn companion_fixture() -> Fixture {
    fixture_opts(Opts { companion: true, ..Opts::default() })
}

#[test]
fn a_direct_party_pick_pays_with_the_guests_items() {
    let mut f = companion_fixture();
    let payment = f.data.infos.get_mut(&FormId(I_DELIVER)).unwrap().end.take();
    f.data.infos.get_mut(&FormId(I_HIRE)).unwrap().begin = payment;
    let (mut host, hirer, _) = host_with_two_guests(&f);
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    let r = open(&mut host, hirer, &[(KEY, 1)]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_HIRE)).unwrap();
    let mut reply = host.party_pick(1, Some(hirer), &items(&[(KEY, 1)]), at, FormId(I_HIRE));
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1);
    assert_eq!(count(&mut host, FormId::PLAYER_REF, CASH), 0);
    reply.items.sort();
    assert_eq!(reply.items, [(FormId(KEY), -1), (FormId(CASH), 50)]);
}

#[test]
fn a_companion_hired_in_party_mode_joins_the_guest_and_stays_friendly_to_every_player() {
    let f = companion_fixture();
    let (mut host, hirer, other) = host_with_two_guests(&f);
    let r = open(&mut host, hirer, &[]);
    let offered = choices(&r);
    let at = offered.iter().position(|i| *i == FormId(I_HIRE)).expect("the hire line is offered");
    let r = host.party_pick(1, Some(hirer), &items(&[]), at, FormId(I_HIRE));
    assert_eq!(r.then, Then::Ended, "the hire ends the talk, as without Party mode");
    assert!(!host.party.talks.contains_key(&1));
    // The guest leads it, not the host: its stand-in is the follow target.
    assert!(host.is_teammate(clerk()), "hired");
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER), "the hiring guest leads it");
    assert_eq!(host.follow_target(clerk()), hirer);
    // Every player is on its side: the other guest, the hirer and the host.
    for p in [other, hirer, FormId::PLAYER_REF] {
        assert!(!host.would_attack(clerk(), p), "the companion would attack {p}: {:?}", host.hostility_text(clerk(), p));
        assert!(!host.would_attack(p, clerk()));
        assert_eq!(host.reaction_to(clerk(), p), fnv_game::provocation::ALLY, "{p}");
    }
    // The hit of another player is a stray one, never a reason to turn.
    assert!(!host.attacked_by(clerk(), other), "a stray hit by the other player");
    assert!(!host.would_attack(clerk(), other));
}

#[test]
fn a_companion_line_of_a_guest_the_host_cannot_name_is_not_run_as_the_hosts() {
    let f = companion_fixture();
    // A guest whose character is not in the session (no stand-in the host knows).
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_HIRE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_HIRE));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
    assert!(!host.is_teammate(clerk()), "not hired as the host's companion");
    assert!(host.coop_party.leader_of(clerk()).is_none());
    assert!(host.party.talks.contains_key(&1), "the talk goes on");
}

#[test]
fn a_party_guest_sends_a_companions_hire_line_over_the_companions_wire() {
    let f = companion_fixture();
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    let mut guest = talking(&f, &mut host, hirer);
    let at = shown(&guest).iter().position(|i| *i == FormId(I_HIRE)).expect("the hire line is shown");
    // The host offers this guest the clerk's hire line (`Game::coop_offers_for`).
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    guest.coop_view.offers.insert(clerk(), vec![FormId(I_HIRE)]);
    guest.choose(at).unwrap();
    assert_eq!(guest.coop_view.out, vec![fnv_game::coop_companions::Request::Line { actor: clerk(), info: FormId(I_HIRE) }]);
    assert!(!guest.party.out.iter().any(|r| matches!(r, Request::Pick { .. })), "not a party pick: {:?}", guest.party.out);
    assert!(guest.party.out.contains(&Request::Leave), "the host's talk is let go");
    assert!(guest.dialogue.is_none(), "the talk ends, as without Party mode");
    // The host runs it as the companions' wire does: the guest leads the clerk.
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

#[test]
fn combat_blocks_the_companion_line_in_either_message_order() {
    let f = companion_fixture();
    for leave_first in [false, true] {
        let (mut host, hirer, _) = host_with_two_guests(&f);
        host.coop_game = true;
        let mut guest = talking(&f, &mut host, hirer);
        let hire = FormId(I_HIRE);
        let at = shown(&guest).iter().position(|&i| i == hire).unwrap();
        guest.coop_view.offers.insert(clerk(), host.coop_offers_for(HIRER, clerk()));
        guest.choose(at).unwrap();
        assert_eq!(guest.coop_view.out, [fnv_game::coop_companions::Request::Line { actor: clerk(), info: hire }]);
        assert!(guest.party.out.contains(&Request::Leave));
        assert_eq!(host.party_led_to(HIRER, clerk(), hire), Some(hire));
        host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
        let before = host.events.len();
        if leave_first {
            assert!(host.party_leave(1));
            host.stop_combat(clerk());
        }
        assert!(host.coop_companion_line(HIRER, clerk(), hire).is_err());
        assert!(!host.party_leave(1));
        assert!(!host.events[before..].iter().any(|e| matches!(e.kind, EventKind::ResultScript { .. })));
        assert_eq!(host.coop_party.leader_of(clerk()), None);
        assert!(!host.is_teammate(clerk()));
        assert_eq!(host.party_led_to(HIRER, clerk(), hire), None);
        host.stop_combat(clerk());
        assert!(host.coop_companion_line(HIRER, clerk(), hire).is_err());
        assert!(choices(&open(&mut host, hirer, &[])).contains(&hire));
        assert_eq!(host.coop_companion_line(HIRER, clerk(), hire), Ok(true));
    }
}

#[test]
fn a_pose_without_a_stand_in_still_identifies_the_interrupted_talk() {
    let f = companion_fixture();
    let mut host = game(&f, false);
    host.coop_game = true;
    let spot = (FormId(CELL), [100.0, 0.0, 0.0]);
    host.party.spots.insert(1, spot);
    host.coop_party.set_spots(BTreeMap::from([(HIRER, spot)]));
    let hire = FormId(I_HIRE);
    assert!(choices(&host.party_open(1, None, &items(&[]), clerk())).contains(&hire));
    assert!(host.coop_offers_for(HIRER, clerk()).contains(&hire));
    assert!(host.party_leave(1));
    host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Alert;
    assert!(host.coop_companion_line_from(Some(1), HIRER, clerk(), hire).is_err());
    assert!(!host.is_teammate(clerk()));
    host.party.retain_talks(|_| false);
    host.stop_combat(clerk());
    assert_eq!(host.coop_companion_line_from(Some(1), HIRER, clerk(), hire), Ok(true));
}

#[test]
fn combat_after_a_successful_companion_answer_does_not_restore_the_introduction() {
    let f = intro_fixture(false);
    let (mut host, hirer, _) = host_with_two_guests(&f);
    host.coop_game = true;
    let hire = FormId(I_HIRE);
    assert!(choices(&open(&mut host, hirer, &[])).contains(&hire));
    assert_eq!(host.coop_companion_line(HIRER, clerk(), hire), Ok(true));
    host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
    assert!(host.party_leave(1));
    assert!(host.said_once(FormId(I_INTRO)));
}

#[test]
fn a_companion_offer_through_an_intercom_keeps_its_own_rules() {
    let f = fixture_opts(Opts { companion: true, intercom: true, ..Opts::default() });
    let (mut host, hirer, _) = host_with_two_guests(&f);
    host.coop_game = true;
    wire_intercom(&mut host);
    let hire = FormId(I_HIRE);
    assert!(choices(&open(&mut host, hirer, &[])).contains(&hire));
    assert_eq!(host.party.talks[&1].conv.through, Some(FormId(TACT_REF)));
    // The companion request still has its own reach check, measured to the actor.
    host.world.get(clerk()).unwrap().pos = [0.0; 3];
    host.awareness.actors.entry(clerk()).or_default().state = fnv_game::awareness::State::Combat;
    assert!(host.party_leave(1));
    assert_eq!(host.coop_companion_line(HIRER, clerk(), hire), Ok(true));
}

// ---- Listen to Conversation in Party mode (#5218) -------------------------------------

#[test]
fn what_a_guests_listeners_lend_is_kept_within_range_and_only_until_it_tells_of_itself_again() {
    let f = fixture();
    let (mut host, _) = host_with_guest(&f, 100.0);
    let lent = [(SPEECH as u16, 80.0), (36, f32::NAN), (23, 100.0), (32, 900.0)];
    // No word of the guest's own character yet: nothing to lend to.
    host.party_set_listeners(1, &lent);
    assert!(!host.party.traits.contains_key(&1));
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 20.0)], ..Default::default() });
    assert!(host.party.traits[&1].listen_boost.is_empty());
    host.party_set_listeners(1, &lent);
    let t = &host.party.traits[&1];
    assert_eq!(t.listen_boost, [(SPEECH as u16, 80.0)].into_iter().collect(), "only a skill or attribute a player can have is lent");
    assert_eq!(t.stats.get(&(SPEECH as u16)), Some(&20.0), "the guest's own value stays its own");
    // A game without the feature never sends the second message.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 20.0)], ..Default::default() });
    assert!(host.party.traits[&1].listen_boost.is_empty());
}

#[test]
fn the_hosts_listeners_lend_to_its_own_talk_and_not_to_a_guests() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    // A player listening to the host lends Speech 80 (`Game::coop_listen_boost`).
    host.coop_listen_boost = [(SPEECH as u16, 80.0)].into_iter().collect();
    // The guest told nothing: its talk is not offered the Speech line, the host's listener
    // notwithstanding.
    let r = open(&mut host, guest, &[]);
    assert!(!choices(&r).contains(&FormId(I_SPEECH)), "the host's listener does not lend to the guest");
    assert_eq!(host.coop_listen_boost.get(&(SPEECH as u16)), Some(&80.0), "the host's boost is put back after the guest's run");
    // The host's own talk is offered it.
    host.party_leave(1);
    host.start_dialogue(clerk(), None).unwrap();
    for _ in 0..8 {
        if host.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            host.skip_response();
        }
    }
    assert!(shown(&host).contains(&FormId(I_SPEECH)), "the host's listener lends to the host's own talk");
}

#[test]
fn losing_the_only_listener_choice_ends_local_and_party_talks() {
    let mut f = fixture_opts(Opts { no_repair: true, ..Opts::default() });
    f.data.infos.get_mut(&FormId(I_HELLO)).unwrap().choices = vec![FormId(T_SPEECH)];
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    host.coop_listen_boost.insert(SPEECH as u16, 80.0);
    host.start_dialogue(clerk(), None).unwrap();
    host.skip_response();
    assert_eq!(shown(&host), [FormId(I_SPEECH)]);
    host.coop_listen_boost.clear();
    assert!(host.refresh_listen_choices());
    assert!(host.dialogue.is_none());
    assert!(host.choose(0).is_err());

    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 20.0)], ..Default::default() });
    host.party_set_listeners(1, &[(SPEECH as u16, 80.0)]);
    let mut guest = talking(&f, &mut host, stand_in);
    assert_eq!(shown(&guest), [FormId(I_SPEECH)]);
    assert!(guest.refresh_listen_choices());
    host.party_set_traits(1, &guest.party_my_traits());
    host.party_set_listeners(1, &guest.party_my_listeners());
    let reply = host.party_refresh(1, Some(stand_in), &items(&[]));
    assert_eq!(reply.then, Then::Ended);
    assert!(!host.party.talks.contains_key(&1));
    guest.party_refresh_reply(reply);
    assert!(guest.dialogue.is_none());
}

#[test]
fn a_guest_asks_for_its_choices_again_when_its_listeners_change() {
    let f = fixture_opts(Opts { speech_in_cell: true, ..Opts::default() });
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    host.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(0x201));
    let mut guest = talking(&f, &mut host, stand_in);
    assert!(!shown(&guest).is_empty() && !shown(&guest).contains(&FormId(I_SPEECH)), "alone, the guest is not offered the Speech line");
    // A listener with Speech 80 joins the guest: the guest asks the host, and tells it the
    // listener's value beside its own.
    guest.coop_listen_boost = [(SPEECH as u16, 80.0)].into_iter().collect();
    assert!(guest.refresh_listen_choices(), "the host is asked");
    assert_eq!(guest.party.out, vec![Request::Refresh]);
    let told = guest.party_my_traits();
    assert!(told.stats.iter().any(|&(c, v)| c == SPEECH as u16 && v < 80.0), "a result script reads the guest's own Speech: {:?}", told.stats);
    let lent = guest.party_my_listeners();
    assert_eq!(lent, vec![(SPEECH as u16, 80.0)], "the listener's Speech is told apart");
    // The host builds the same line's choices again with it: nothing is said again.
    host.party_set_traits(1, &told);
    host.party_set_listeners(1, &lent);
    let r = host.party_refresh(1, Some(stand_in), &items(&[]));
    assert!(r.lines.is_empty(), "no line is said again: {:?}", r.lines);
    assert!(choices(&r).contains(&FormId(I_SPEECH)), "the boosted Speech passes in the guest's cell");
    assert_eq!(host.party.acting_at, None, "the guest's place only applies during the refresh");
    guest.party_refresh_reply(r.clone());
    assert!(shown(&guest).contains(&FormId(I_SPEECH)), "the guest shows the new list");
    // A busy host: the choices stay, nothing is said on screen, and it is asked again later.
    guest.party.out.clear();
    guest.party.clock += MIN_GAP;
    assert!(guest.refresh_listen_choices());
    guest.party_refresh_reply(Reply::refused(Refusal::HostBusy));
    assert!(std::mem::take(&mut guest.party.refresh_again));
    assert!(guest.party.notice.is_none() && shown(&guest).contains(&FormId(I_SPEECH)));
    guest.party.clock += MIN_GAP;
    assert!(!guest.refresh_listen_choices(), "not at once");
    guest.party.clock += REFRESH_RETRY;
    assert!(guest.refresh_listen_choices());
    // No answer: the talk goes on and it is asked again.
    guest.party.clock += WAIT + 0.1;
    guest.party_tick();
    assert!(std::mem::take(&mut guest.party.refresh_again));
    assert!(guest.party.notice.is_none() && shown(&guest).contains(&FormId(I_SPEECH)));
    // A pick while a refresh is out goes to the host, and the refresh's answer is not taken.
    assert!(guest.refresh_listen_choices());
    // Pick immediately, before the refresh's own cooldown expires.
    let at = shown(&guest).iter().position(|i| *i == FormId(I_SPEECH)).unwrap();
    guest.choose(at).unwrap();
    assert!(matches!(guest.party.out.last(), Some(Request::Pick { .. })), "{:?}", guest.party.out);
    assert!(guest.party.refresh_again, "the choices shown next are asked for again");
    guest.party_refresh_reply(r);
    assert!(shown(&guest).is_empty(), "the pick is still waited for");
    // Asked again while its answer is not yet shown, or with no choices on screen, nothing goes.
    guest.party.out.clear();
    guest.dialogue.as_mut().unwrap().choices.clear();
    assert!(!guest.refresh_listen_choices());
    assert!(guest.party.out.is_empty());
}

#[test]
fn a_refresh_without_a_talk_or_out_of_reach_is_refused() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    assert_eq!(host.party_refresh(1, Some(guest), &items(&[])).then, Then::Refused(Refusal::NoTalk));
    let _ = open(&mut host, guest, &[]);
    host.world.get(guest).unwrap().pos = [100_000.0, 0.0, 0.0];
    assert_eq!(host.party_refresh(1, Some(guest), &items(&[])).then, Then::Refused(Refusal::OutOfReach));
}

// ---- a companion whose first hire only its introduction offers (#8570) ---------------------

fn intro_fixture(intro_needs_key: bool) -> Fixture {
    fixture_opts(Opts { companion: true, intro_hire: true, intro_needs_key, ..Opts::default() })
}

fn stage(g: &Game) -> i32 {
    g.quests.get(&FormId(QC)).map(|q| q.stage()).unwrap_or(0)
}

#[test]
fn a_first_hire_over_the_companions_wire_runs_the_introduction_that_leads_to_it_first() {
    let f = intro_fixture(false);
    let (mut host, _hirer, _other) = host_with_two_guests(&f);
    // Offered: the clerk's introduction leads to it (the hire is one of its choices).
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), Some(vec![FormId(I_INTRO)]));
    assert_eq!(stage(&host), 0);
    // Taken over the wire without the talk: the introduction runs first in the host's
    // world, as the original runs it before its player can hire, then the hire.
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    assert_eq!(stage(&host), 10, "the introduction's result ran");
    assert!(host.said.contains(&(clerk(), FormId(I_INTRO))), "and it is said (Say Once)");
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

#[test]
fn a_first_hire_after_a_party_talk_walked_to_it_runs_nothing_again() {
    let f = intro_fixture(false);
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    // The guest's Party-mode talk on the host: the introduction is said there, its choice
    // is the hire.
    let r = open(&mut host, hirer, &[]);
    assert!(choices(&r).contains(&FormId(I_HIRE)), "{:?}", r.then);
    assert!(host.said.contains(&(clerk(), FormId(I_INTRO))));
    // Its pick comes over the companions' wire (Party mode sends it there): the way is
    // the said introduction, which Say Once holds back now but which was walked.
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    let events = host.events.len();
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    let results = host.events[events..].iter().filter(|e| matches!(e.kind, EventKind::ResultScript { .. })).count();
    assert_eq!(results, 1, "only the hire's result ran: {:?}", &host.events[events..]);
}

#[test]
fn a_party_hire_stands_though_its_introduction_closed_the_way_for_a_new_talk() {
    let f = fixture_opts(Opts { companion: true, intro_hire: true, intro_before_stage: true, ..Opts::default() });
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    let r = open(&mut host, hirer, &[]);
    assert!(choices(&r).contains(&FormId(I_HIRE)), "{:?}", r.then);
    assert_eq!(stage(&host), 10);
    // The introduction's own condition fails now: no new talk leads to the hire, and no
    // other guest is offered it. The guest in the talk that offers it still is.
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), None);
    assert!(host.coop_offers_for(OTHER, clerk()).is_empty());
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    // Its pick comes over the companions' wire; the talk may be let go before it is read.
    assert!(host.party_leave(1));
    let events = host.events.len();
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    let results = host.events[events..].iter().filter(|e| matches!(e.kind, EventKind::ResultScript { .. })).count();
    assert_eq!(results, 1, "only the hire's result ran: {:?}", &host.events[events..]);
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

#[test]
fn a_party_pick_that_goes_on_to_the_hire_line_makes_the_companion_the_guests() {
    // The choice's own line does not hire; its follow-up, said next with no choice between,
    // does, as Veronica's (INFO 0x00147788, then 0x00147789).
    let f = goes_on_to_hire_fixture();
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    let r = open(&mut host, hirer, &[]);
    assert_eq!(host.party_led_to(HIRER, clerk(), FormId(I_HIRE)), Some(FormId(I_CHAT)), "the talk leads to the hire");
    let r = pick_chat(&mut host, hirer, &r);
    assert_eq!(r.then, Then::Ended, "the hire ends the talk");
    // The guest's game says both, one after the other; the host's world says the same two
    // for the others, and the hire line is not said beside them.
    let said = vec![(FormId(T_CHAT), FormId(I_CHAT)), (FormId(T_HIRE), FormId(I_HIRE))];
    assert_eq!(r.lines, said);
    assert_eq!(Vec::from(host.party.echo[&1].queue.clone()), said);
    assert!(host.speech.iter().all(|s| s.speaker != clerk()));
    assert_eq!(stage(&host), 10, "the first line's result ran");
    assert!(host.is_teammate(clerk()), "hired");
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER), "by the guest, not the host");
}

/// The introduction offers a line (`T_CHAT`) that moves the quest to stage 10 and goes on to
/// the hire line. The introduction itself changes nothing.
fn goes_on_to_hire_fixture() -> Fixture {
    let mut f = fixture_opts(Opts { companion: true, intro_hire: true, ..Opts::default() });
    let intro = f.data.infos.get_mut(&FormId(I_INTRO)).unwrap();
    intro.choices = vec![FormId(T_CHAT)];
    let result = (intro.begin.take(), intro.end.take());
    let chat = f.data.infos.get_mut(&FormId(I_CHAT)).unwrap();
    chat.follow_ups = vec![FormId(I_HIRE)];
    (chat.begin, chat.end) = result;
    f
}

/// Guest 1 picks `T_CHAT` of the choices `r`.
fn pick_chat(host: &mut Game, hirer: FormId, r: &Reply) -> Reply {
    let at = choices(r).iter().position(|i| *i == FormId(I_CHAT)).expect("the line before the hire is offered");
    host.party_pick(1, Some(hirer), &items(&[]), at, FormId(I_CHAT))
}

#[test]
fn a_hire_over_the_wire_after_leaving_the_last_choices_runs_the_line_before_it_once() {
    let f = goes_on_to_hire_fixture();
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    open(&mut host, hirer, &[]);
    assert!(host.party_leave(1));
    assert_eq!(stage(&host), 0);
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    let events = host.events.len();
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    let results = host.events[events..].iter().filter(|e| matches!(e.kind, EventKind::ResultScript { .. })).count();
    assert_eq!(results, 2, "the line before the hire, and the hire: {:?}", &host.events[events..]);
    assert_eq!(stage(&host), 10);
    assert!(host.said.contains(&(clerk(), FormId(I_CHAT))));
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

#[test]
fn a_pick_whose_result_closes_the_hire_goes_on_as_any_other_line() {
    // The hire is for stage 0 only, and the line before it sets stage 10.
    let mut f = goes_on_to_hire_fixture();
    f.data.infos.get_mut(&FormId(I_HIRE)).unwrap().conditions = stage_zero();
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    let r = open(&mut host, hirer, &[]);
    assert_eq!(host.party_led_to(HIRER, clerk(), FormId(I_HIRE)), Some(FormId(I_CHAT)));
    let r = pick_chat(&mut host, hirer, &r);
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    assert!(choices(&r).contains(&FormId(I_CHAT)), "the topic list follows, as after any line: {:?}", r.then);
    assert!(host.party.talks.contains_key(&1), "the talk goes on");
    assert!(!host.is_teammate(clerk()), "not hired");
}

#[test]
fn a_pick_whose_result_opens_the_hire_hires() {
    // The hire is for any other stage than 0, so it is not foreseen before the line runs.
    let mut f = goes_on_to_hire_fixture();
    let mut conds = stage_zero();
    conds[0].cmp = fnv_game::cond::Cmp::Ne;
    f.data.infos.get_mut(&FormId(I_HIRE)).unwrap().conditions = conds;
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    let r = open(&mut host, hirer, &[]);
    assert_eq!(host.party_led_to(HIRER, clerk(), FormId(I_HIRE)), None);
    let r = pick_chat(&mut host, hirer, &r);
    assert_eq!(r.then, Then::Ended);
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

/// `GetStage QClerk == 0`, on the speaker: the condition of an introduction for that stage.
fn stage_zero() -> Vec<fnv_game::cond::Condition> {
    let f = fixture_opts(Opts { companion: true, intro_hire: true, intro_before_stage: true, ..Opts::default() });
    f.data.infos[&FormId(I_INTRO)].conditions.clone()
}

#[test]
fn a_follow_up_hire_charges_the_guest_and_returns_the_change() {
    let mut f = goes_on_to_hire_fixture();
    let payment = f.data.infos.get_mut(&FormId(I_DELIVER)).unwrap().end.take();
    f.data.infos.get_mut(&FormId(I_HIRE)).unwrap().begin = payment;
    let (mut host, hirer, _) = host_with_two_guests(&f);
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    let r = open(&mut host, hirer, &[(KEY, 1)]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let mut r = host.party_pick(1, Some(hirer), &items(&[(KEY, 1)]), at, FormId(I_CHAT));
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1);
    assert_eq!(count(&mut host, FormId::PLAYER_REF, CASH), 0);
    r.items.sort();
    assert_eq!(r.items, vec![(FormId(KEY), -1), (FormId(CASH), 50)]);
}

#[test]
fn the_way_to_a_hire_is_judged_with_the_guests_own_items() {
    // The hire is for whoever carries the key: this guest does, the host's player does not.
    let key = fixture_opts(Opts { companion: true, intro_hire: true, intro_needs_key: true, ..Opts::default() });
    let mut f = goes_on_to_hire_fixture();
    f.data.infos.get_mut(&FormId(I_HIRE)).unwrap().conditions = key.data.infos[&FormId(I_INTRO)].conditions.clone();
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    open(&mut host, hirer, &[]);
    assert_eq!(host.party_led_to(HIRER, clerk(), FormId(I_HIRE)), None);
    let r = open(&mut host, hirer, &[(KEY, 1)]);
    assert_eq!(host.party_led_to(HIRER, clerk(), FormId(I_HIRE)), Some(FormId(I_CHAT)));
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(hirer), &items(&[(KEY, 1)]), at, FormId(I_CHAT));
    assert_eq!(r.lines.len(), 2);
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

#[test]
fn a_new_party_talk_that_does_not_offer_the_hire_takes_it_back() {
    let f = fixture_opts(Opts { companion: true, intro_hire: true, intro_before_stage: true, ..Opts::default() });
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    open(&mut host, hirer, &[]);
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    assert!(host.party_leave(1));
    let r = open(&mut host, hirer, &[]);
    assert!(!choices(&r).contains(&FormId(I_HIRE)), "greeted without the introduction: {:?}", r.then);
    assert!(host.coop_offers_for(HIRER, clerk()).is_empty());
    assert!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)).is_err());
    assert!(!host.is_teammate(clerk()), "not hired");
}

#[test]
fn a_hire_only_one_of_two_ways_to_a_line_teaches_is_found_that_way() {
    // Both questions lead to the same answer; only the second teaches the hire topic.
    let mut f = fixture_opts(Opts { companion: true, submenu: true, intro_hire: true, ..Opts::default() });
    f.data.top_level.clear();
    f.data.infos.get_mut(&FormId(I_INTRO)).unwrap().choices = vec![FormId(T_ASK), FormId(T_CHAT)];
    let chat = f.data.infos.get_mut(&FormId(I_CHAT)).unwrap();
    chat.choices = vec![FormId(T_YES)];
    chat.add_topics = vec![FormId(T_HIRE)];
    let (mut host, _hirer, _other) = host_with_two_guests(&f);
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), Some(vec![FormId(I_INTRO), FormId(I_CHAT), FormId(I_YES)]));
}

#[test]
fn learning_a_topic_can_hide_the_only_link_from_hire() {
    let mut f = fixture_opts(Opts { companion: true, submenu: true, intro_hire: true, ..Opts::default() });
    f.data.top_level.clear();
    f.data.infos.get_mut(&FormId(I_INTRO)).unwrap().choices = vec![FormId(T_ASK), FormId(T_CHAT)];
    f.data.infos.get_mut(&FormId(I_ASK)).unwrap().add_topics = vec![FormId(T_HIRE)];
    f.data.infos.get_mut(&FormId(I_CHAT)).unwrap().choices = vec![FormId(T_YES)];
    f.data.linked_from.insert(FormId(T_YES), vec![FormId(T_HIRE)]);
    f.data.infos.get_mut(&FormId(I_HIRE)).unwrap().link_from.push(FormId(T_YES));
    f.data.topics.get_mut(&FormId(T_HIRE)).unwrap().insert(0, FormId(I_BYE));
    f.data.infos.get_mut(&FormId(I_BYE)).unwrap().topic = Some(FormId(T_HIRE));
    let (mut host, _, _) = host_with_two_guests(&f);
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), Some(vec![FormId(I_INTRO), FormId(I_CHAT), FormId(I_YES)]));
}

#[test]
fn a_party_hire_must_still_have_a_running_quest() {
    let f = fixture_opts(Opts { companion: true, intro_hire: true, intro_before_stage: true, ..Opts::default() });
    let (mut host, hirer, _) = host_with_two_guests(&f);
    assert!(choices(&open(&mut host, hirer, &[])).contains(&FormId(I_HIRE)));
    assert!(host.party_leave(1));
    assert!(host.stop_quest(FormId(QC)));
    assert!(host.coop_offers_for(HIRER, clerk()).is_empty());
    assert!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)).is_err());
    assert!(!host.is_teammate(clerk()));
}

#[test]
fn a_top_level_hire_topic_is_answered_as_the_list_answers_it_though_a_link_from_names_it() {
    let mut f = companion_fixture();
    f.data.top_level.retain(|&t| t == FormId(T_HIRE));
    f.data.linked_from.insert(FormId(GREETING), vec![FormId(T_HIRE)]);
    f.data.topics.get_mut(&FormId(T_HIRE)).unwrap().push(FormId(I_CHAT));
    let linked = f.data.infos.get_mut(&FormId(I_CHAT)).unwrap();
    linked.link_from.push(FormId(GREETING));
    linked.topic = Some(FormId(T_HIRE));
    let (mut host, _hirer, _other) = host_with_two_guests(&f);
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), Some(vec![FormId(I_HELLO)]));
}

#[test]
fn a_first_hire_the_introduction_reaches_through_its_follow_up_is_offered_and_runs_both() {
    let f = fixture_opts(Opts { companion: true, intro_hire: true, intro_follow_up: true, ..Opts::default() });
    let (mut host, _hirer, _other) = host_with_two_guests(&f);
    // The introduction offers nothing itself: its follow-up, said next with no choice
    // between, offers the hire.
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), Some(vec![FormId(I_INTRO), FormId(I_WELCOME)]));
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    assert_eq!(stage(&host), 10, "the introduction's result ran");
    assert!(host.said.contains(&(clerk(), FormId(I_WELCOME))), "and its follow-up was said");
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}

#[test]
fn a_first_hire_no_talk_leads_to_now_is_neither_offered_nor_run() {
    // The introduction is for whoever carries the key; the host's player does not.
    let f = intro_fixture(true);
    let (mut host, _hirer, _other) = host_with_two_guests(&f);
    assert_eq!(host.coop_hire_way(clerk(), FormId(I_HIRE)), None);
    assert!(host.coop_offers_for(HIRER, clerk()).is_empty());
    assert!(matches!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Err(fnv_game::coop_companions::Refusal::Conditions(_))));
    assert!(!host.is_teammate(clerk()), "not hired");
    assert_eq!(stage(&host), 0, "nothing of the introduction ran");
}

#[test]
fn a_guests_goodbye_trade_line_opens_the_barter_on_its_own_screen_and_ends_the_talk() {
    // #8568: a vendor's trade line carries the Goodbye flag, so it was asked of the host and the
    // barter menu opened on the host's screen.
    check_guest_goodbye_trade(&fixture_opts(Opts { trade: true, goodbye_trade: true, no_repair: true, ..Opts::default() }));
}

#[test]
fn an_unflagged_goodbye_topic_trade_also_releases_the_vendor() {
    // The topic ends the conversation even though its line has no Goodbye flag.
    check_guest_goodbye_trade(&fixture_opts(Opts { trade_is_goodbye_topic: true, no_repair: true, ..Opts::default() }));
}

#[test]
fn a_goodbye_topic_trade_asked_for_as_the_line_begins_opens_before_the_talk_ends() {
    // The trade waits for the line (#9764) and is dropped with the talk, so it opens first.
    let mut f = fixture_opts(Opts { trade_is_goodbye_topic: true, no_repair: true, ..Opts::default() });
    let line = f.data.infos.get_mut(&FormId(I_TRADE)).unwrap();
    std::mem::swap(&mut line.begin, &mut line.end);
    check_guest_goodbye_trade(&f);
}

fn check_guest_goodbye_trade(f: &Fixture) {
    let (mut host, stand_in) = host_with_guest(f, 100.0);
    let next_guest = host.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [120.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    let mut guest = talking(f, &mut host, stand_in);
    let at = shown(&guest).iter().position(|i| *i == FormId(I_TRADE)).expect("the trade is offered");
    guest.choose(at).unwrap();
    assert!(guest.party.out.is_empty(), "nothing is asked of the host: {:?}", guest.party.out);
    let mark = guest.events.len();
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    assert!(guest.events[mark..].iter().any(|e| matches!(e.kind, EventKind::MenuOpened { menu } if menu == menus::BARTER)), "the barter opens here");
    assert!(guest.dialogue.is_none(), "the Goodbye line ended the talk");
    assert_eq!(guest.party.out, vec![Request::Leave], "the guest sends exactly one Leave and no Pick");
    assert_eq!(guest.menu, Some(menus::BARTER), "the menu stays open after the talk");
    assert!(host.events.iter().all(|e| !matches!(e.kind, EventKind::MenuOpened { menu } if menu == menus::BARTER)), "the host never opened barter");

    let open_for_next = |host: &mut Game| host.party_open(2, Some(next_guest), &items(&[]), clerk());
    assert_eq!(open_for_next(&mut host).then, Then::Refused(Refusal::Busy));
    for request in std::mem::take(&mut guest.party.out) {
        assert_eq!(request, Request::Leave);
        assert!(host.party_leave(1));
    }
    assert!(matches!(open_for_next(&mut host).then, Then::Choices { .. }));
    assert_eq!(guest.menu, Some(menus::BARTER));
}

/// #8918: a story greeting the host gives a guest beside the NPC while the host stands
/// elsewhere. Its quest condition reads the host's quest (the shared story); its condition on
/// the player's place reads the guest, the player of that talk, so the guest is greeted
/// though the host is in another cell. The host's own talk still reads the host's place.
#[test]
fn a_guest_beside_the_npc_gets_its_story_greeting_while_the_host_is_away() {
    let f = fixture_opts(Opts { hello_story: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(0x201));
    assert!(host.set_stage(FormId(QC), 10));
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines.first().map(|l| l.1), Some(FormId(I_HELLO)), "greeted: {r:?}");
    host.party_leave(1);
    assert_eq!(host.party.acting_at, None, "the guest's place is the player's only for its request");
    assert_eq!(host.select_line(clerk(), Some(FormId::PLAYER_REF), FormId(GREETING)), None, "the host is not in the clerk's cell: its own talk is not greeted so");
    let why = host.why_nothing_to_say(clerk(), Some(FormId::PLAYER_REF), FormId(GREETING));
    assert!(why.contains(&hello_id()) && why.contains("GetInSameCell") && !why.contains("GetStage"), "{why}");
}

/// #8918: the quest side of the same greeting is the host's: before its stage, a guest beside
/// the NPC has nothing to say from it, and the refusal names the condition that held it back.
#[test]
fn a_story_greeting_waits_for_the_hosts_quest_and_says_which_condition_held_it() {
    let f = fixture_opts(Opts { hello_story: true, no_repair: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.then, Then::Refused(Refusal::NothingToSay), "{r:?}");
    let why = host.why_nothing_to_say(clerk(), Some(FormId::PLAYER_REF), FormId(GREETING));
    assert!(why.starts_with("1 line(s) of") && why.contains(&hello_id()) && why.contains("GetStage"), "{why}");
    assert!(host.set_stage(FormId(QC), 10));
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines.first().map(|l| l.1), Some(FormId(I_HELLO)), "at stage 10: {r:?}");
}

/// The greeting's FormID as the refusal's log line writes it.
fn hello_id() -> String {
    FormId(I_HELLO).to_string()
}

/// One frame of the player standing in `trigger`: its OnTrigger block runs unless the
/// trigger waits for a conversation, as nvf-play's `script_trigger::update` does. Returns
/// whether it took the player's movement.
fn stands_in(g: &mut Game, trigger: u32) -> bool {
    g.player.clear_all_control_locks();
    if !g.trigger_waits_for_talk(FormId(trigger)) {
        g.ref_event(FormId(trigger), fnv_game::game::event::ON_TRIGGER, Some(fnv_script::vm::Value::Ref(FormId::PLAYER_REF.0)), Some(FormId::PLAYER_REF));
    }
    g.controls_locked()[0]
}

/// #6807, a co-op host in Camp McCarran: the trigger that holds the player until the clerk's
/// greeting took the controls again behind the open conversation, whose lines had already
/// given them back, and nothing gave them back after it. While this player talks no trigger
/// takes its frame's run, as in single player, where the game stands still behind the talk.
#[test]
fn a_trigger_does_not_take_the_controls_again_behind_the_players_own_talk() {
    let f = fixture_opts(Opts { boxes: true, ..Opts::default() });
    let mut g = game(&f, false);
    assert!(stands_in(&mut g, BOX_REF) && stands_in(&mut g, OTHER_REF), "outside a conversation both hold the player");
    g.coop_game = true;
    g.world_runs_in_menu = true;
    assert!(stands_in(&mut g, BOX_REF) && stands_in(&mut g, OTHER_REF), "a co-op game changes nothing outside a conversation");
    g.start_dialogue(clerk(), None).unwrap();
    assert!(!stands_in(&mut g, BOX_REF) && !stands_in(&mut g, OTHER_REF), "the conversation is open");
    assert!(g.end_dialogue());
    assert!(stands_in(&mut g, BOX_REF) && stands_in(&mut g, OTHER_REF), "it is over: the scripts run again");
}

/// The same trigger with a guest in the conversation and the host's own player in the box:
/// only the trigger whose script names the guest's speaker waits; every other one runs.
#[test]
fn only_a_trigger_that_names_the_speaker_waits_for_a_guests_talk() {
    let f = fixture_opts(Opts { boxes: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 50.0);
    host.coop_game = true;
    host.world_runs_in_menu = true;
    assert!(stands_in(&mut host, BOX_REF));
    choices(&open(&mut host, guest, &[]));
    assert!(!stands_in(&mut host, BOX_REF), "the clerk talks to the guest");
    assert!(stands_in(&mut host, OTHER_REF), "a trigger that does not ask about the clerk goes on");
    assert!(host.party_leave(1));
    assert!(stands_in(&mut host, BOX_REF), "the guest's talk is over");
    // Another player's talk heard over the wire (no Party mode) counts the same.
    host.coop_talking.insert(clerk());
    assert!(!stands_in(&mut host, BOX_REF) && stands_in(&mut host, OTHER_REF));
}
