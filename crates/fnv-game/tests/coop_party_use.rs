//! Party mode: a talk or a box that a guest's use of an object opens later
//! (`fnv_game::coop_party_use`, #9950). A synthetic plugin built in memory with a
//! made-up script for the case of the Sink and the Toaster [observed:
//! `fnvtool script decompile`, OldWorldBlues.esm SCPT `0x0100F05D`, `0x0100F077`]. In the fixture,
//! activation sets a variable. GameMode starts a talk or shows a box after a stage change.
//! MenuMode 1001 reads the button and pays for each piece of scrap. No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::{Refusal, Reply, Then};
use fnv_game::coop_party_menu::{HostBox, MenuReply, MenuThen, HOST_BOX};
use fnv_game::coop_party_use::Shown;
use fnv_game::data::{info_flag, topic_type};
use fnv_game::game::{menus, ActMode, Game, GameConfig, MessageBox};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

const CELL: u32 = 0x200;
const MSG: u32 = 0x300;
const SCRAP: u32 = 0x301;
const PAY: u32 = 0x302;
const QUEST: u32 = 0x900;
const SCRIPT: u32 = 0x901;
const SINK_BASE: u32 = 0x940;
const SINK: u32 = 0x340;
/// An activator with a script like the sink's that is no talking activator, as a door or a
/// terminal is. Its box waits for a stage nothing sets: the sink's own stage would have the
/// panel show its box on the host's screen, where its script always runs, in every test.
const PANEL_SCRIPT: u32 = 0x902;
const PANEL_BASE: u32 = 0x941;
const PANEL: u32 = 0x341;
const NPC: u32 = 0x920;
const NPC_REF: u32 = 0x320;
const GREETING: u32 = 0x930;
const GOODBYE: u32 = 0x931;
const T_MENU: u32 = 0x932;
const T_CHAT: u32 = 0x933;
const I_HELLO: u32 = 0xA01;
const I_BYE: u32 = 0xA02;
const I_MENU: u32 = 0xA03;
const I_CHAT: u32 = 0xA04;
/// The stage the menu line sets.
const ASKED: i32 = 10;

const SOURCE: &str = "short iTalk\nshort iMenu\nshort iButton\nshort iCount\n\
     begin MenuMode 1001\nset iButton to GetButtonPressed\nif iButton == 1\nset iCount to player.GetItemCount TestScrap\n\
     player.AddItem TestPay iCount\nplayer.RemoveItem TestScrap iCount\nendif\nend\n\
     begin GameMode\nif iTalk == 0 && iMenu == 0 && GetStage TestQuest >= 10\nShowMessage TestSinkMsg iMenu\nset iMenu to 1\nendif\n\
     if iTalk > 0\nActivate\nset iTalk to iTalk - 1\nendif\nend\n\
     begin OnActivate\nif IsActionRef player\nset iTalk to 1\nendif\nend\n";
const VARS: &[(u32, &str, u8)] = &[(1, "sSource", 0), (2, "iTalk", 1), (3, "iMenu", 1), (4, "iButton", 1), (5, "iCount", 1)];

fn id(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn topic(form: u32, edid: &str, ty: u8, flags: u8, info: u32, goodbye: u16, end: Vec<Subrecord>) -> Vec<u8> {
    let trdt = [id(0), id(50), vec![0; 4], vec![1, 0, 0, 0], id(0), vec![0; 4]].concat();
    let mut line = vec![sub(b"DATA", vec![0, 0, goodbye as u8, (goodbye >> 8) as u8]), sub(b"QSTI", id(QUEST))];
    line.extend([sub(b"TRDT", trdt), sub(b"NAM1", z(edid)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))]);
    line.extend(unit(0, &[], &[], &[]));
    line.push(sub(b"NEXT", vec![]));
    line.extend(end);
    line.push(sub(b"ANAM", id(NPC)));
    let subs = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![ty, flags])];
    [record(b"DIAL", 0, form, &subs), group(form.to_le_bytes(), 7, &record(b"INFO", 0, info, &line))].concat()
}

fn plugin_bytes(source: &str) -> Vec<u8> {
    let scpt = |form: u32, edid: &str, source: &str| {
        let mut subs = vec![sub(b"EDID", z(edid))];
        subs.extend(unit(0, &script(&[(0, None, Vec::new())]), VARS, &[]));
        subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
        record(b"SCPT", 0, form, &subs)
    };
    let asked = format!("GetStage TestQuest >= {ASKED}");
    assert!(SOURCE.contains(&asked));
    let panel = SOURCE.replace(&asked, "GetStage TestQuest >= 20");
    let quest = [sub(b"EDID", z("TestQuest")), sub(b"DATA", [vec![1u8, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat()), sub(b"INDX", (ASKED as i16).to_le_bytes().to_vec()), sub(b"QSDT", vec![0])];
    let mesg = [sub(b"EDID", z("TestSinkMsg")), sub(b"DESC", z("A sink: %.0f.")), sub(b"ITXT", z("Leave")), sub(b"ITXT", z("Fill")), sub(b"DNAM", u32s(&[1]))];
    let misc = |form: u32, edid: &str| record(b"MISC", 0, form, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())]);
    let npc = |form: u32, edid: &str| record(b"NPC_", 0, form, &[sub(b"EDID", z(edid))]);
    let none = || unit(0, &[], &[], &[]);
    // `SetStage TestQuest 10`.
    let ask = unit(0, &st(0x1039, &[le16(2), vec![b'r'], le16(1), vec![b'n'], ASKED.to_le_bytes().to_vec()].concat()), &[], &[QUEST]);
    let dial = [
        topic(GREETING, "GREETING", topic_type::TOPIC, 0, I_HELLO, 0, none()),
        topic(GOODBYE, "GOODBYE", topic_type::CONVERSATION, 0, I_BYE, info_flag::GOODBYE, none()),
        topic(T_MENU, "TestMenu", topic_type::TOPIC, 2, I_MENU, info_flag::GOODBYE, ask),
        topic(T_CHAT, "TestChat", topic_type::TOPIC, 2, I_CHAT, 0, none()),
    ]
    .concat();
    let refs = [
        record(b"ACHR", 0, NPC_REF, &[sub(b"EDID", z("TestVoiceREF")), sub(b"NAME", id(NPC)), sub(b"DATA", vec![0; 24])]),
        record(b"REFR", 0, SINK, &[sub(b"EDID", z("TestSinkREF")), sub(b"NAME", id(SINK_BASE)), sub(b"DATA", vec![0; 24])]),
        record(b"REFR", 0, PANEL, &[sub(b"EDID", z("TestPanelREF")), sub(b"NAME", id(PANEL_BASE)), sub(b"DATA", vec![0; 24])]),
    ]
    .concat();
    let cells = [record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"MESG", &record(b"MESG", 0, MSG, &mesg)),
        top(b"MISC", &[misc(SCRAP, "TestScrap"), misc(PAY, "TestPay")].concat()),
        top(b"NPC_", &[npc(0x7, "Player"), npc(NPC, "TestVoice")].concat()),
        top(b"QUST", &record(b"QUST", 0, QUEST, &quest)),
        top(b"ACTI", &record(b"ACTI", 0, PANEL_BASE, &[sub(b"EDID", z("TestPanel")), sub(b"SCRI", id(PANEL_SCRIPT))])),
        top(b"TACT", &record(b"TACT", 0, SINK_BASE, &[sub(b"EDID", z("TestSink")), sub(b"SCRI", id(SCRIPT))])),
        top(b"SCPT", &[scpt(SCRIPT, "TestSinkScript", source), scpt(PANEL_SCRIPT, "TestPanelScript", &panel)].concat()),
        top(b"DIAL", &dial),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    fixture_with(SOURCE)
}

fn fixture_with(source: &str) -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(source), "CoopPartyUse.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    for r in [NPC_REF, SINK, PANEL] {
        g.world.get(FormId(r)).unwrap().cell = Some(FormId(CELL));
    }
    let e = g.extra.entry(FormId(SINK)).or_default();
    e.talking_actor = Some(FormId(NPC_REF));
    e.talking_actor_set = true;
    g
}

/// A host with Party mode on and guest 1 beside the sink, whose game takes a talk unasked or not.
fn host(f: &Fixture, takes: bool) -> Game<'_> {
    let mut g = game(f);
    g.party.on = true;
    if takes {
        g.party.shows_to = BTreeSet::from([1]);
    }
    let spot = g.space_pos(FormId(SINK)).expect("the sink is placed");
    g.party.spots.insert(1, spot);
    g
}

fn guest(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    g.coop_guest = true;
    g.party.remote = true;
    g
}

fn items(list: &[(u32, i32)]) -> BTreeMap<FormId, i32> {
    list.iter().map(|&(i, n)| (FormId(i), n)).collect()
}

fn count(g: &mut Game, item: u32) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, FormId(item)).unwrap()
}

fn var(g: &Game, name: &str) -> f64 {
    g.ref_var_named(FormId(SINK), name).unwrap_or(0.0)
}

fn set(g: &mut Game, name: &str, to: f64) {
    assert!(g.set_ref_var_named(FormId(SINK), name, to));
}

/// Guest 1 used the sink and is in its talk.
fn in_the_talk(f: &Fixture) -> (Game<'_>, Reply) {
    let mut g = host(f, true);
    g.party_activate(1, None, &items(&[]), FormId(SINK));
    let r = talk(&mut g);
    (g, r)
}

/// Guest 1 used the sink and has the box its talk led to.
fn at_the_box(f: &Fixture) -> Game<'_> {
    let (mut g, r) = in_the_talk(f);
    pick(&mut g, &r, &items(&[]), I_MENU);
    g.party.shows.clear();
    assert!(g.party.menu.boxes.contains_key(&1));
    g
}

/// What the host tells a guest whose box it gave up.
fn no_box() -> (u8, Shown) {
    (1, Shown::Box(MenuReply { then: MenuThen::Done, items: vec![] }))
}

/// Whether anything is open, or about to be, on this game's own screen; what it is goes to the
/// test's output.
fn opens_here(g: &mut Game) -> bool {
    for _ in 0..5 {
        g.tick();
    }
    let mut open = Vec::new();
    if let Some(c) = &g.dialogue {
        open.push(format!("dialogue with {} through {:?}", c.actor, c.through));
    }
    if !g.script_talks.is_empty() {
        open.push(format!("script_talks {:?}", g.script_talks));
    }
    if let Some(b) = &g.message_box {
        open.push(format!("message_box {b:?}"));
    }
    if !g.boxes.is_empty() {
        open.push(format!("boxes {:?}", g.boxes));
    }
    if let Some(m) = g.menu {
        open.push(format!("menu {m}"));
    }
    if !open.is_empty() {
        println!("open on this screen: {}", open.join("; "));
    }
    !open.is_empty()
}

/// The one talk shown to guest 1.
fn talk(g: &mut Game) -> Reply {
    let mut shows = std::mem::take(&mut g.party.shows);
    assert_eq!(shows.len(), 1, "{shows:?}");
    match shows.remove(0) {
        (1, Shown::Talk { actor, through, reply }) => {
            assert_eq!((actor, through), (FormId(NPC_REF), Some(FormId(SINK))));
            reply
        }
        other => panic!("not a talk for guest 1: {other:?}"),
    }
}

/// Guest 1 picks the line `info` of the talk `r` offered.
fn pick(g: &mut Game, r: &Reply, mine: &BTreeMap<FormId, i32>, info: u32) -> Reply {
    let Then::Choices { choices, .. } = &r.then else { panic!("not choices: {r:?}") };
    let at = choices.iter().position(|c| c.info == FormId(info)).expect("the line is offered");
    g.party_pick(1, None, mine, at, FormId(info))
}

#[test]
fn a_talk_a_guests_use_begins_opens_for_the_guest_and_its_box_trades_the_guests_items() {
    let f = fixture();
    let mut g = host(&f, true);
    g.world.add_item(FormId::PLAYER_REF, FormId(SCRAP), 7).unwrap();
    let mine = items(&[(SCRAP, 3)]);
    assert_eq!(g.party_activate(1, None, &mine, FormId(SINK)), MenuReply { then: MenuThen::Done, items: vec![] });
    let r = talk(&mut g);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))]);
    assert!(!opens_here(&mut g), "never on the host's screen");
    // A line that ends nothing leaves the talk open; the menu line ends it, and leads to the box.
    let r = pick(&mut g, &r, &mine, I_CHAT);
    assert!(matches!(r.then, Then::Choices { .. }) && g.party.shows.is_empty());
    assert_eq!(pick(&mut g, &r, &mine, I_MENU).then, Then::Ended);
    let shows = std::mem::take(&mut g.party.shows);
    assert_eq!(shows, vec![(1, Shown::Box(MenuReply { then: MenuThen::Shown { message: FormId(MSG), buttons: 2, hidden: vec![], vars: vec![0.0] }, items: vec![] }))]);
    assert!(!opens_here(&mut g), "nor the box");
    let mut r = g.party_button(1, None, &mine, 1);
    r.items.sort();
    assert_eq!(r, MenuReply { then: MenuThen::Done, items: vec![(FormId(SCRAP), -3), (FormId(PAY), 3)] });
    assert_eq!((count(&mut g, SCRAP), count(&mut g, PAY)), (7, 0), "the host's own items are untouched");
    assert!(!opens_here(&mut g) && g.party.shows.is_empty());
}

#[test]
fn the_last_choice_can_lead_straight_to_another_talk_for_the_same_guest() {
    let f = fixture_with(&SOURCE.replace("ShowMessage TestSinkMsg iMenu", "Activate"));
    let (mut g, r) = in_the_talk(&f);
    g.coop_talking.insert(FormId(NPC_REF));
    assert_eq!(pick(&mut g, &r, &items(&[]), I_MENU).then, Then::Ended);
    let next = talk(&mut g);
    assert!(matches!(next.then, Then::Choices { .. }));
    assert!(g.party.talks.contains_key(&1) && !opens_here(&mut g));
    for info in [I_MENU, I_HELLO] {
        g.party_echo_tick();
        let heard = g.speech.iter().map(|s| (s.speaker, s.through, s.info)).collect::<Vec<_>>();
        assert_eq!(heard, vec![(FormId(NPC_REF), Some(FormId(SINK)), FormId(info))]);
        g.party_echo_tick();
        assert_eq!(g.speech[0].info, FormId(info));
        for _ in 0..2000 {
            if g.speech.is_empty() {
                break;
            }
            g.tick();
        }
        assert!(g.speech.is_empty());
    }
    g.party.spots.insert(2, g.party.spots[&1]);
    assert_eq!(g.party_open(2, None, &items(&[]), FormId(SINK)).then, Then::Refused(Refusal::Busy));
    assert!(matches!(pick(&mut g, &next, &items(&[]), I_CHAT).then, Then::Choices { .. }));
}

#[test]
fn a_scripted_talk_checks_the_guests_cell_and_echoes_at_the_activator() {
    use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
    use fnv_script::vm::{ArgValue, Value};

    let mut f = fixture_with(&SOURCE.replace("\nActivate\n", "\nStartConversation player TestMenu\n"));
    // GetInSameCell on the speaker, as in the Party story greeting fixture.
    f.data.infos.get_mut(&FormId(I_MENU)).unwrap().conditions.push(Condition {
        cmp: Cmp::Eq,
        or: false,
        run_on: RunOn::Subject,
        function: 32,
        params: vec![ArgValue::Value(Value::Ref(FormId::PLAYER_REF.0))],
        rhs: Operand::Value(1.0),
    });
    let mut g = host(&f, true);
    g.cfg.package_interval = Some(10.0);
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL + 1));
    let at = g.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
    g.party_activate(1, Some(at), &items(&[]), FormId(SINK));
    assert_eq!(g.walk_up_pending(FormId(SINK)), None);
    let echo = &g.party.echo[&1];
    assert_eq!((echo.speaker, echo.through, echo.target), (FormId(NPC_REF), Some(FormId(SINK)), Some(at)));
    assert_eq!(g.party.acting_at, None);
    assert!(g.party.menu.boxes.contains_key(&1));
}

#[test]
fn an_announced_speaker_or_a_host_menu_stops_the_greeting_before_its_result() {
    let f = fixture_with(&SOURCE.replace("\nActivate\n", "\nStartConversation player TestMenu\n"));
    for menu in [false, true] {
        let mut g = host(&f, true);
        if menu {
            g.menu = Some(menus::MESSAGE);
        } else {
            // A different player is still hearing the last line. The host's talk has ended.
            g.coop_talking.insert(FormId(NPC_REF));
            g.coop_talking_others.insert(FormId(NPC_REF));
        }
        assert_eq!(g.party_activate(1, None, &items(&[]), FormId(SINK)), MenuReply::refused(Refusal::Busy));
        assert!(g.quests.get(&FormId(QUEST)).is_none_or(|q| q.stage() < ASKED));
        assert!(!g.said.contains(&(FormId(NPC_REF), FormId(I_MENU))));
        assert!(g.party.shows.is_empty() && g.party.menu.boxes.is_empty());
        g.menu = None;
        g.coop_talking.clear();
        g.coop_talking_others.clear();
        g.party_activate(1, None, &items(&[]), FormId(SINK));
        assert!(g.party.menu.boxes.contains_key(&1));
    }
}

#[test]
fn a_button_can_trade_but_cannot_run_the_hosts_busy_greeting() {
    let source = SOURCE.replace("set iTalk to 1", "ShowMessage TestSinkMsg iMenu")
        .replace("if iButton == 1", "if iButton == 1\nStartConversation player TestMenu");
    let f = fixture_with(&source);
    let mut g = host(&f, true);
    let mine = items(&[(SCRAP, 2)]);
    assert!(matches!(g.party_activate(1, None, &mine, FormId(SINK)).then, MenuThen::Shown { .. }));
    g.start_script_dialogue(FormId(SINK), None).unwrap();
    let mut paid = g.party_button(1, None, &mine, 1);
    paid.items.sort();
    assert_eq!(paid.items, vec![(FormId(SCRAP), -2), (FormId(PAY), 2)]);
    assert!(g.quests.get(&FormId(QUEST)).is_none_or(|q| q.stage() < ASKED));
    assert!(!g.said.contains(&(FormId(NPC_REF), FormId(I_MENU))));
    assert_eq!(g.dialogue.as_ref().map(|c| c.actor), Some(FormId(NPC_REF)));
    assert!(g.party.shows.is_empty());
}

#[test]
fn a_button_that_starts_a_talk_leaves_game_mode_until_the_end() {
    let source = SOURCE.replace("set iTalk to 1", "ShowMessage TestSinkMsg iMenu")
        .replace("set iButton to GetButtonPressed", "set iButton to GetButtonPressed\nStartConversation player TestChat")
        .replace("begin GameMode", "begin GameMode\nset iCount to iCount + 1");
    let f = fixture_with(&source);
    let mut g = host(&f, true);
    assert!(matches!(g.party_activate(1, None, &items(&[]), FormId(SINK)).then, MenuThen::Shown { .. }));
    assert_eq!(g.party_button(1, None, &items(&[]), 0).then, MenuThen::Done);
    assert!(matches!(talk(&mut g).then, Then::Choices { .. }));
    assert_eq!(var(&g, "iCount"), 0.0);
    assert!(g.party_left(1, None, &items(&[])));
    assert_eq!(var(&g, "iCount"), 1.0);
}

#[test]
fn a_second_use_cannot_run_a_busy_speakers_line() {
    let f = fixture_with(&SOURCE.replace("\nActivate\n", "\nStartConversation player TestMenu\n"));
    let mut g = host(&f, true);
    g.party.shows_to.insert(2);
    g.party.spots.insert(2, g.party.spots[&1]);
    assert!(matches!(g.party_open(1, None, &items(&[]), FormId(SINK)).then, Then::Choices { .. }));
    assert_eq!(g.party_activate(2, None, &items(&[]), FormId(SINK)).then, MenuThen::Refused(Refusal::Busy));
    assert!(!g.said.contains(&(FormId(NPC_REF), FormId(I_MENU))));
    assert!(g.party.talks.contains_key(&1) && g.party.shows.is_empty());
}

#[test]
fn another_guest_cannot_change_what_an_open_device_box_will_run() {
    let f = fixture();
    let device = FormId(SINK);
    let mine = items(&[(SCRAP, 3)]);
    for agreed in [false, true] {
        let mut g = at_the_box(&f);
        g.party.spots.insert(2, g.party.spots[&1]);
        if agreed {
            g.party.shows_to.insert(2);
        }
        assert_eq!(g.party_activate(2, None, &mine, device), MenuReply::refused(Refusal::Busy));
        assert_eq!(var(&g, "iTalk"), 0.0);
        assert_eq!(g.party_open(2, None, &mine, device).then, Then::Refused(Refusal::Busy));
        if !agreed {
            // A legacy box was already open when guest 1 took the device.
            let old = g.party.menu.boxes[&1].clone();
            g.party.menu.boxes.insert(2, old);
            assert_eq!(g.party_button(2, None, &mine, 1), MenuReply::refused(Refusal::Busy));
        }
        let mut paid = g.party_button(1, None, &mine, 1);
        paid.items.sort();
        assert_eq!(paid.items, vec![(FormId(SCRAP), -3), (FormId(PAY), 3)]);
        assert!(g.party.shows.is_empty() && !g.party_use_open());
        assert_eq!(count(&mut g, PAY), 0);
        assert!(matches!(g.party_open(2, None, &mine, device).then, Then::Choices { .. }));
    }
}

#[test]
fn a_direct_talk_that_ends_at_once_gets_one_follow_up_frame() {
    let source = SOURCE.replace("\nActivate\n", "\nStartConversation player TestMenu\n");
    let f = fixture_with(&source);
    let mut g = host(&f, true);
    g.party_activate(1, None, &items(&[]), FormId(SINK));
    assert!(matches!(&g.party.shows[..], [
        (1, Shown::Talk { reply: Reply { then: Then::Ended, .. }, .. }),
        (1, Shown::Box(MenuReply { then: MenuThen::Shown { message: FormId(MSG), .. }, .. }))
    ]), "{:?}", g.party.shows);
    assert!(!opens_here(&mut g));
    // Even a script that keeps requesting the same short talk stops after one more.
    let f = fixture_with(&source.replace("set iTalk to 1", "set iTalk to 3"));
    let mut g = host(&f, true);
    g.party_activate(1, None, &items(&[]), FormId(SINK));
    assert_eq!(g.party.shows.len(), 2);
    assert_eq!(var(&g, "iTalk"), 1.0);
}

#[test]
fn the_hosts_own_use_and_a_game_with_party_mode_off_are_as_they_were() {
    let f = fixture();
    for party in [true, false] {
        let mut g = if party { host(&f, true) } else { game(&f) };
        g.activate(FormId::PLAYER_REF, FormId(SINK), ActMode::Hand).unwrap();
        g.tick();
        assert_eq!(g.script_talks, vec![FormId(SINK)], "the talk is the host's own (party {party})");
        assert!(g.party.shows.is_empty() && g.party.talks.is_empty());
    }
}

/// A guest on a build without the feature is told nothing, and the script runs as it did.
#[test]
fn a_guest_whose_game_does_not_take_it_is_shown_nothing() {
    let f = fixture();
    let mut g = host(&f, false);
    assert_eq!(g.party_activate(1, None, &items(&[]), FormId(SINK)), MenuReply { then: MenuThen::Done, items: vec![] });
    assert!(g.party.shows.is_empty() && g.party.talks.is_empty());
    assert_eq!(var(&g, "iTalk"), 1.0, "its GameMode block is the next frame's");
}

/// The host's own frames leave the script alone while the guest is in its talk or at its box,
/// though a flag it acts on is set.
#[test]
fn the_objects_script_waits_while_the_guest_has_its_talk_or_box() {
    let f = fixture();
    let (mut g, _) = in_the_talk(&f);
    assert!(g.set_stage(FormId(QUEST), ASKED));
    assert!(!opens_here(&mut g), "the box is the guest's");
    assert_eq!(var(&g, "iMenu"), 0.0);
    let mut g = at_the_box(&f);
    set(&mut g, "iTalk", 1.0);
    assert!(!opens_here(&mut g), "the talk is the guest's");
    assert_eq!(var(&g, "iTalk"), 1.0);
}

#[test]
fn party_mode_going_off_in_a_talk_gives_the_object_back_to_the_host() {
    let f = fixture();
    let (mut g, _) = in_the_talk(&f);
    g.party.on = false;
    g.party_use_tick(|_| true, |_| true);
    assert!(g.party.talks.is_empty());
    assert!(!opens_here(&mut g));
    g.activate(FormId::PLAYER_REF, FormId(SINK), ActMode::Hand).unwrap();
    g.tick();
    assert_eq!(g.script_talks, vec![FormId(SINK)]);
}

/// The host still has the guest in a talk that the guest's game lost.
#[test]
fn a_guest_with_a_stale_talk_on_the_host_can_use_the_object_again() {
    let f = fixture();
    let (mut g, _) = in_the_talk(&f);
    assert_eq!(g.party_activate(1, None, &items(&[]), FormId(SINK)).then, MenuThen::Done);
    assert!(matches!(talk(&mut g).then, Then::Choices { .. }));
    assert!(g.party.talks.contains_key(&1) && !opens_here(&mut g));
}

#[test]
fn a_guest_that_loaded_or_is_down_or_far_gives_the_object_back() {
    let f = fixture();
    // Its game says that nothing is open there any more.
    let (mut g, _) = in_the_talk(&f);
    assert!(g.set_stage(FormId(QUEST), ASKED));
    g.party_nothing_open(1);
    assert!(g.party.talks.is_empty() && g.party.shows.is_empty() && !opens_here(&mut g));
    assert_eq!(var(&g, "iMenu"), 1.0, "what the talk had set is spent");
    let mut g = at_the_box(&f);
    set(&mut g, "iTalk", 1.0);
    g.party_nothing_open(1);
    assert!(g.party.menu.boxes.is_empty() && !opens_here(&mut g));
    assert_eq!(var(&g, "iTalk"), 0.0);
    // The host sees it down, or far off, and it says nothing.
    for far in [true, false] {
        let away = |g: &mut Game| {
            if far {
                g.party.spots.get_mut(&1).unwrap().1[0] += 5000.0;
            }
            g.party_use_tick(|_| true, |_| far);
        };
        let (mut g, _) = in_the_talk(&f);
        assert!(g.set_stage(FormId(QUEST), ASKED));
        away(&mut g);
        assert!(g.party.talks.is_empty() && !opens_here(&mut g), "far {far}");
        assert_eq!(var(&g, "iMenu"), 1.0);
        let mut g = at_the_box(&f);
        away(&mut g);
        assert!(g.party.menu.boxes.is_empty(), "far {far}");
        assert_eq!(g.party.shows, vec![no_box()], "the guest is told");
    }
}

#[test]
fn an_abandoned_use_cannot_change_the_next_occupants_karma() {
    let f = fixture_with(&SOURCE.replace("begin GameMode", "begin GameMode\nRewardKarma 5"));
    for loading in [false, true] {
        let (mut g, _) = in_the_talk(&f);
        g.party.traits.insert(1, Default::default());
        g.party.changed.clear();
        assert!(g.set_stage(FormId(QUEST), ASKED));
        g.loading = loading;
        g.party_use_tick(|_| false, |_| true);
        let next = fnv_game::coop_party::Traits::default();
        g.party.traits.insert(1, next.clone());
        g.loading = false;
        g.party_use_tick(|_| true, |_| true);
        assert_eq!(var(&g, "iMenu"), 1.0);
        assert!(g.party.changed.is_empty());
        assert_eq!(g.party.traits[&1], next);
    }
}

#[test]
fn a_vetoed_guest_activation_leaves_the_hosts_pending_frame_alone() {
    let f = fixture();
    let mut g = host(&f, true);
    g.activate(FormId::PLAYER_REF, FormId(SINK), ActMode::Hand).unwrap();
    assert_eq!(var(&g, "iTalk"), 1.0);
    g.run_query("Begin Function {}\nSetEventHandlerAlt \"ShowOff:OnPreActivate\" (Begin Function {ref actor, int allowed}\nSetFunctionValue 0\nEnd)\nEnd", Default::default()).unwrap();
    assert_eq!(g.party_activate(1, None, &items(&[]), FormId(SINK)), MenuReply { then: MenuThen::Done, items: vec![] });
    assert_eq!(var(&g, "iTalk"), 1.0);
    assert!(g.party.shows.is_empty() && !g.party_use_open());
    g.tick();
    assert_eq!(g.script_talks, vec![FormId(SINK)]);
}

#[test]
fn a_vetoed_host_activation_does_not_take_over_a_guests_device() {
    let f = fixture();
    let (mut g, r) = in_the_talk(&f);
    g.run_query("Begin Function {}\nSetEventHandlerAlt \"ShowOff:OnPreActivate\" (Begin Function {ref actor, int allowed}\nSetFunctionValue 0\nEnd)\nEnd", Default::default()).unwrap();
    let used = g.activate(FormId::PLAYER_REF, FormId(SINK), ActMode::Hand).unwrap();
    assert_eq!(used["result"], "prevented");
    assert_eq!(pick(&mut g, &r, &items(&[]), I_MENU).then, Then::Ended);
    assert!(g.party.menu.boxes.contains_key(&1));
    assert!(!opens_here(&mut g));
}

/// The host uses the sink while the guest has its box: the host's talk opens, and the guest's
/// pick still trades the guest's items. The next use of a guest holds the object again.
#[test]
fn the_hosts_use_during_a_guests_box_is_not_lost() {
    let f = fixture();
    for tick_first in [false, true] {
        let mut g = at_the_box(&f);
        g.activate(FormId::PLAYER_REF, FormId(SINK), ActMode::Hand).unwrap();
        if tick_first {
            g.tick();
        }
        let mut r = g.party_button(1, None, &items(&[(SCRAP, 3)]), 1);
        r.items.sort();
        assert_eq!(r.items, vec![(FormId(SCRAP), -3), (FormId(PAY), 3)]);
        assert_eq!(count(&mut g, PAY), 0);
        assert!(g.party.shows.is_empty() && g.party.talks.is_empty());
        if !tick_first {
            g.tick();
        }
        assert_eq!(g.script_talks, vec![FormId(SINK)]);
        g.script_talks.clear();
        g.party_use_tick(|_| true, |_| true);
        g.party_activate(1, None, &items(&[]), FormId(SINK));
        talk(&mut g);
        set(&mut g, "iTalk", 1.0);
        assert!(!opens_here(&mut g));
    }
}

#[test]
fn a_menu_query_sees_the_guests_message_box_during_the_trade_only() {
    let source = SOURCE.replace("set iButton to GetButtonPressed",
        "if MenuMode 1001 && MenuMode 1 == 0\nset iButton to GetButtonPressed\nendif");
    let source = format!("{source}begin MenuMode 1\nplayer.SetPos X 456\nset iButton to 42\nend\n");
    let f = fixture_with(&source);
    for covered in [false, true] {
        let mut g = at_the_box(&f);
        if covered {
            // A legacy trade can run while a host box covers the inventory.
            g.party.shows_to.clear();
            g.cfg.modal_message_boxes = true;
            g.open_menu(menus::INVENTORY);
            g.show_box_buttons(FormId(MSG), 2);
            assert_eq!(g.pipboy_under_message(), Some(menus::INVENTORY));
        }
        let before = (g.menu, g.menu_under, g.boxes.clone());
        let mut paid = g.party_button(1, None, &items(&[(SCRAP, 2)]), 1);
        paid.items.sort();
        assert_eq!(paid.items, vec![(FormId(SCRAP), -2), (FormId(PAY), 2)]);
        assert_eq!(var(&g, "iButton"), 1.0);
        assert_eq!(g.player_moved_by, None);
        assert_eq!((g.menu, g.menu_under, g.boxes.clone()), before);
    }
}

#[test]
fn a_button_during_loading_offers_the_box_again_and_trades_once() {
    let f = fixture();
    let mut g = at_the_box(&f);
    let mine = items(&[(SCRAP, 3)]);
    g.loading = true;
    let retry = g.party_button(1, None, &mine, 1);
    assert_eq!(retry, MenuReply { then: MenuThen::Shown { message: FormId(MSG), buttons: 2, hidden: vec![], vars: vec![0.0] }, items: vec![] });
    assert_eq!(g.party_button_busy(1), retry);
    g.party.menu.boxes.insert(2, panel_box());
    assert_eq!(g.party_button_busy(2), MenuReply::refused(Refusal::Busy));
    g.loading = false;
    g.menu = Some(menus::MESSAGE);
    assert_eq!(g.party_button(1, None, &mine, 1), retry);
    g.menu = None;
    let mut paid = g.party_button(1, None, &mine, 1);
    paid.items.sort();
    assert_eq!(paid.items, vec![(FormId(SCRAP), -3), (FormId(PAY), 3)]);
    assert_eq!(g.party_button(1, None, &mine, 1), MenuReply::refused(Refusal::NoTalk));
    assert_eq!(g.party.menu.boxes.get(&2), Some(&panel_box()));
}

#[test]
fn a_trade_cannot_move_or_damage_the_host_on_the_guests_behalf() {
    for command in [
        "player.MoveTo TestVoiceREF",
        "player.DamageActorValue Health 1",
        "set iCount to player.SetPos X 123",
        "EnablePlayerControls",
    ] {
        let source = SOURCE.replace("set iCount to", &format!("{command}\nset iCount to"));
        let f = fixture_with(&source);
        let mut g = at_the_box(&f);
        let result = g.party_button(1, None, &items(&[(SCRAP, 2)]), 1);
        assert_eq!(result, MenuReply { then: MenuThen::Done, items: vec![] }, "{command}");
        assert_eq!(var(&g, "iButton"), 0.0);
        assert_eq!(g.player_moved_by, None);
    }
}

#[test]
fn a_button_can_move_an_object_but_not_the_host_through_a_variable() {
    let source = SOURCE.replace("short iCount", "short iCount\nref rTarget")
        .replace("set iCount to", "set rTarget to player\nrTarget.SetPos X 123\nTestVoiceREF.SetPos X 234\nset iCount to");
    let f = fixture_with(&source);
    let mut g = at_the_box(&f);
    let before = g.world.get(FormId::PLAYER_REF).unwrap().pos;
    g.party_button(1, None, &items(&[]), 1);
    assert_eq!(g.world.get(FormId(NPC_REF)).unwrap().pos[0], 234.0);
    assert_eq!(g.world.get(FormId::PLAYER_REF).unwrap().pos, before);
    assert_eq!(g.player_moved_by, None);
}

/// A loading screen, or a box of another object, in the way of what the talk set.
#[test]
fn what_a_talk_set_is_spent_when_its_box_cannot_be_shown() {
    let f = fixture();
    let (mut g, _) = in_the_talk(&f);
    assert!(g.set_stage(FormId(QUEST), ASKED));
    g.loading = true;
    assert!(g.party_left(1, None, &items(&[])));
    assert_eq!(var(&g, "iMenu"), 0.0, "no script runs under a loading screen");
    g.loading = false;
    assert!(!opens_here(&mut g), "it waits to be given up");
    g.party_use_tick(|_| true, |_| true);
    assert_eq!(var(&g, "iMenu"), 1.0);
    assert!(!opens_here(&mut g) && !g.party_use_open());

    let (mut g, _) = in_the_talk(&f);
    assert!(g.set_stage(FormId(QUEST), ASKED));
    g.party.menu.boxes.insert(1, panel_box());
    assert!(g.party_left(1, None, &items(&[])));
    assert_eq!(var(&g, "iMenu"), 1.0);
    assert!(g.party.shows.is_empty() && !opens_here(&mut g));
    assert_eq!(g.party.menu.boxes.get(&1), Some(&panel_box()), "the box it answers stays");
}

#[test]
fn the_end_of_the_session_leaves_nothing_to_open_on_the_host() {
    let f = fixture();
    let (mut g, _) = in_the_talk(&f);
    assert!(g.set_stage(FormId(QUEST), ASKED) && g.party_use_open());
    g.loading = true;
    assert!(!g.party_use_end(), "asked again after the loading");
    g.loading = false;
    assert!(g.party_use_end());
    g.party = Default::default();
    assert_eq!(var(&g, "iMenu"), 1.0);
    assert!(!opens_here(&mut g));
}

fn panel_box() -> HostBox {
    HostBox { reference: FormId(PANEL), vars: vec![], state: MessageBox { message: FormId(MSG), buttons: 2, pressed: None, owner: Some("panel".into()), hidden: vec![] } }
}

/// Such a script on an object that is no talking activator: as without the feature.
#[test]
fn an_object_that_does_not_talk_stays_as_it_was() {
    let f = fixture();
    let flag = |g: &Game| g.ref_var_named(FormId(PANEL), "iTalk").unwrap();
    let mut g = host(&f, true);
    assert_eq!(g.party_activate(1, None, &items(&[]), FormId(PANEL)), MenuReply { then: MenuThen::Done, items: vec![] });
    assert!(g.party.shows.is_empty());
    assert_eq!(flag(&g), 1.0, "its GameMode block is the next frame's");
    g.party.menu.boxes.insert(1, panel_box());
    g.tick();
    assert_eq!(flag(&g), 0.0, "and is not held while its box is up");
    g.party.spots.get_mut(&1).unwrap().1[0] += 5000.0;
    g.party_use_tick(|_| true, |_| true);
    g.party_nothing_open(1);
    assert!(g.party.menu.boxes.contains_key(&1) && g.party.shows.is_empty(), "its box waits for the guest's button");
    // Unlike distance, DOWN cancels even a non-talking MenuMode trade.
    g.party_use_tick(|_| true, |_| false);
    assert!(!g.party.menu.boxes.contains_key(&1));
    assert_eq!(g.party.shows, vec![no_box()]);
}

#[test]
fn a_guest_that_leaves_in_the_middle_leaves_nothing_open_on_the_host() {
    let f = fixture();
    let none = items(&[]);
    // In the talk, with the box asked for and not shown yet.
    let (mut g, _) = in_the_talk(&f);
    assert!(g.set_stage(FormId(QUEST), ASKED));
    g.party_use_tick(|_| true, |_| true);
    assert!(g.party.talks.contains_key(&1), "a guest that is here keeps its talk");
    g.party_use_tick(|_| false, |_| true);
    assert_eq!(var(&g, "iMenu"), 1.0, "spent for nobody");
    assert!(g.party.talks.is_empty() && !opens_here(&mut g));
    // With the box up and a talk to open: gone, out of reach, or Party mode off.
    for why in ["gone", "far", "off"] {
        let mut g = at_the_box(&f);
        set(&mut g, "iTalk", 1.0);
        match why {
            "far" => g.party.spots.get_mut(&1).unwrap().1[0] += 5000.0,
            "off" => g.party.on = false,
            _ => {}
        }
        g.party_use_tick(|_| why != "gone", |_| true);
        assert!(g.party.menu.boxes.is_empty(), "{why}");
        assert_eq!(var(&g, "iTalk"), 0.0, "{why}");
        assert!(!opens_here(&mut g), "{why}");
        assert_eq!(g.party.shows, if why == "far" { vec![no_box()] } else { vec![] }, "{why}");
        assert_eq!(count(&mut g, PAY), 0);
    }
    // It walks off after a line that asked for the box: no box it could not answer.
    let mut g = host(&f, true);
    g.party_activate(1, None, &none, FormId(SINK));
    talk(&mut g);
    assert!(g.set_stage(FormId(QUEST), ASKED));
    g.party.spots.get_mut(&1).unwrap().1[0] += 5000.0;
    assert!(g.party_left(1, None, &none));
    assert_eq!(var(&g, "iMenu"), 1.0);
    assert!(g.party.shows.is_empty() && g.party.menu.boxes.is_empty() && !opens_here(&mut g));
    // It walks away from the talk: over, and the sink is free for the host again.
    let mut g = host(&f, true);
    g.party_activate(1, None, &none, FormId(SINK));
    talk(&mut g);
    assert!(g.party_left(1, None, &none));
    assert!(!opens_here(&mut g));
    g.activate(FormId::PLAYER_REF, FormId(SINK), ActMode::Hand).unwrap();
    g.tick();
    assert_eq!(g.script_talks, vec![FormId(SINK)]);
}

#[test]
fn a_guests_game_takes_a_talk_only_when_it_is_free_and_knows_the_speaker() {
    let f = fixture();
    let (npc, sink) = (FormId(NPC_REF), Some(FormId(SINK)));
    let mut g = guest(&f);
    assert!(!g.party_talk_shown(FormId(0xDEAD), None), "no such actor");
    assert!(!g.party_talk_shown(npc, Some(FormId(NPC_REF))), "not a talking activator");
    g.menu = Some(menus::MESSAGE);
    assert!(!g.party_talk_shown(npc, sink), "in a menu");
    g.menu = None;
    g.party.remote = false;
    assert!(!g.party_talk_shown(npc, sink), "Party mode off");
    g.party.remote = true;
    assert!(g.party_talk_shown(npc, sink));
    assert!(!g.party_talk_shown(npc, sink), "one is opening already");
    // The answer that follows opens it as any other.
    let mut h = host(&f, true);
    h.party_activate(1, None, &items(&[]), FormId(SINK));
    g.party_reply(talk(&mut h));
    assert_eq!(g.dialogue.as_ref().map(|c| (c.actor, c.through)), Some((npc, sink)));
    assert!(!g.party_talk_shown(npc, sink), "in a talk");
    // The host's own game never takes one.
    assert!(!h.party_talk_shown(npc, sink));
}

#[test]
fn a_box_waits_until_the_guest_is_free_and_a_newer_use_drops_it() {
    let f = fixture();
    let boxed = MenuReply { then: MenuThen::Shown { message: FormId(MSG), buttons: 2, hidden: vec![], vars: vec![] }, items: vec![(FormId(PAY), 2)] };
    let mut g = guest(&f);
    g.menu = Some(menus::MESSAGE);
    g.party_box_shown(boxed.clone());
    assert_eq!(count(&mut g, PAY), 2, "its items come at once");
    g.party_menu_tick();
    assert!(g.message_box.is_none(), "in a menu");
    g.menu = None;
    g.party_menu_tick();
    assert_eq!(g.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some(HOST_BOX));
    // The host gave it up: up or still waiting, it goes.
    g.party_box_shown(MenuReply { then: MenuThen::Done, items: vec![] });
    assert!(g.message_box.is_none());
    let mut g = guest(&f);
    g.party_box_shown(boxed.clone());
    g.party_box_shown(MenuReply { then: MenuThen::Done, items: vec![] });
    g.party_menu_tick();
    assert!(g.message_box.is_none() && g.party.menu.later.is_none());
    // Another use answered meanwhile: the box from before is not to be answered any more.
    let mut g = guest(&f);
    g.party_box_shown(boxed.clone());
    g.party_menu_reply(MenuReply::refused(Refusal::Busy));
    assert!(g.party.menu.later.is_some(), "a use the host did not run changes nothing");
    g.party_menu_reply(MenuReply { then: MenuThen::Done, items: vec![] });
    g.party_menu_tick();
    assert!(g.message_box.is_none() && g.party.menu.later.is_none());
}
