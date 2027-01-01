//! What a story quest puts in a co-op guest's hands (`fnv_game::coop_quest_tools`) and the
//! panels and terminals that move a quest (`fnv_game::coop_party_menu`), #10012. A synthetic
//! plugin compiled from source at build time, with made-up names and numbers: a quest that
//! supplies a weapon's charges, the weapon, the procedure it starts, a panel and a terminal,
//! and quests that make an item work while the player has it.
//! No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::combat::CombatRequest;
use fnv_game::coop::HostStory;
use fnv_game::coop_party::{Refusal, Request};
use fnv_game::coop_party_menu::{MenuReply, MenuThen};
use fnv_game::game::{ActMode, Game, GameConfig, InstKey};
use fnv_game::trace::EventKind;
use fnv_game::{terminal, GameData};
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarType};
use fnv_script::vm::Value;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::BTreeMap;

const CELL: u32 = 0x200;
const QUEST: u32 = 0x900;
const PROC: u32 = 0x901;
const GUN: u32 = 0x910;
const CHARGE: u32 = 0x911;
const MARK: u32 = 0x912;
const BLAST: u32 = 0x913;
const OTHER_BLAST: u32 = 0x914;
const PANEL: u32 = 0x915;
const LEVER: u32 = 0x916;
const TERM: u32 = 0x917;
const SUBMENU: u32 = 0x918;
const NOPE: u32 = 0x919;
const PANEL_REF: u32 = 0x300;
const LEVER_REF: u32 = 0x301;
const TERM_REF: u32 = 0x302;
const S_QUEST: u32 = 0xA00;
const S_PROC: u32 = 0xA01;
const S_GUN: u32 = 0xA02;
const S_MARK: u32 = 0xA03;
const S_PANEL: u32 = 0xA04;
const S_LEVER: u32 = 0xA05;
/// Two items with a quest each that makes them work, and two quests that count the same item
/// and are part of the story.
const FLASK: u32 = 0x91A;
const BAND: u32 = 0x91B;
const DRINK: u32 = 0x91C;
const EASE: u32 = 0x91D;
const WET: u32 = 0x91E;
const EASING: u32 = 0x91F;
const SIP: u32 = 0x920;
const FLASK_QUEST: u32 = 0x902;
const BAND_QUEST: u32 = 0x903;
const TALLY_QUEST: u32 = 0x904;
const STAGE_QUEST: u32 = 0x905;
const S_FLASK: u32 = 0xA06;
const S_BAND: u32 = 0xA07;
const S_TALLY: u32 = 0xA08;
const S_STAGE: u32 = 0xA09;
/// The flask quest's delay in frames of [`game`] (2 s).
const FLASK_FRAMES: usize = 4;

const FORMS: &[(&str, u32, &[u8; 4])] = &[
    ("player", 0x14, b"REFR"),
    ("TQ", QUEST, b"QUST"),
    ("TProc", PROC, b"QUST"),
    ("TGun", GUN, b"WEAP"),
    ("TCharge", CHARGE, b"AMMO"),
    ("TMark", MARK, b"ACTI"),
    ("TBlast", BLAST, b"EXPL"),
    ("TNope", NOPE, b"MESG"),
    ("TFlask", FLASK, b"MISC"),
    ("TBand", BAND, b"MISC"),
    ("TDrink", DRINK, b"SPEL"),
    ("TEase", EASE, b"SPEL"),
    ("TEasing", EASING, b"MGEF"),
    ("TSip", SIP, b"MESG"),
];
const QUEST_VARS: &[&str] = &["Ready", "Setting", "LastDay"];

/// Three charges when the player has the gun and none, set up and not on the day of the last
/// strike.
const QUEST_SRC: &str = "scn TQScript\nshort Ready\nshort Setting\nshort LastDay\nbegin GameMode\nif player.GetItemCount TGun >= 1\nif player.GetItemCount TCharge == 0 && GetQuestRunning TProc == 0\nif Ready == 1 && TQ.Setting == 3\nif LastDay != 8\nplayer.AddItem TCharge 3\nendif\nendif\nendif\nendif\nend\n";
const GUN_SRC: &str = "scn TGunScript\nbegin OnFire\nif TQ.Ready == 1\nStartQuest TProc\nendif\nend\n";
const PROC_SRC: &str = "scn TProcScript\nbegin GameMode\nplayer.PlaceAtMe TMark 1\nStopQuest TProc\nend\n";
/// The object the procedure places: its blast, and the day of the strike. It names the quest
/// it is part of.
const MARK_SRC: &str = "scn TMarkScript\nshort bDone\nbegin OnLoad\nif bDone == 0 && GetQuestRunning TProc == 0\nset bDone to 1\nPlaceAtMe TBlast 1\nset TQ.LastDay to 8\nendif\nend\n";
const PANEL_SRC: &str = "scn TPanelScript\nbegin OnActivate\nif GetObjectiveDisplayed TQ 7\nset TQ.Ready to 1\nSetObjectiveCompleted TQ 7 1\nelse\nShowMessage TNope\nendif\nend\n";
/// It moves the quest, but uses itself too: the user's own game's.
const LEVER_SRC: &str = "scn TLeverScript\nbegin OnActivate\nset TQ.Ready to 1\nActivate\nend\n";
/// Works as long as it is held.
const FLASK_SRC: &str = "scn TFlaskScript\nbegin GameMode\nif player.GetItemCount TFlask >= 1\nplayer.CastImmediateOnSelf TDrink\nShowMessage TSip\nendif\nend\n";
/// Used up, one at a time.
const BAND_SRC: &str = "scn TBandScript\nbegin GameMode\nif player.HasMagicEffect TEasing == 0\nif player.GetItemCount TBand >= 1\nplayer.CastImmediateOnSelf TEase\nplayer.RemoveItem TBand 1\nendif\nendif\nend\n";
/// Keeps a variable.
const TALLY_SRC: &str = "scn TTallyScript\nshort Tally\nbegin GameMode\nif player.GetItemCount TFlask >= 1\nset Tally to Tally + 1\nplayer.CastImmediateOnSelf TEase\nendif\nend\n";
/// Moves a quest.
const STAGE_SRC: &str = "scn TStageScript\nbegin GameMode\nif player.GetItemCount TFlask >= 1\nSetStage TQ 10\nplayer.CastImmediateOnSelf TEase\nendif\nend\n";
const PICK_SRC: &str = "set TQ.Setting to 3\nSetObjectiveDisplayed TQ 7 1\nForceTerminalBack\n";

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        FORMS.iter().find(|f| f.0.eq_ignore_ascii_case(editor_id)).map(|f| FormInfo { form: f.1, sig: *f.2 })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        FORMS.iter().find(|f| f.1 == form).map(|f| FormInfo { form: f.1, sig: *f.2 })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        FORMS.iter().find(|f| f.1 == form).map(|f| f.0.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, form: u32) -> Option<Vec<VarDecl>> {
        (form == QUEST).then(|| QUEST_VARS.iter().zip(1..).map(|(n, index)| VarDecl { index, name: n.to_string(), ty: VarType::Int }).collect())
    }
}

/// The subrecords of a unit compiled from `src`.
fn compiled(table: &FunctionTable, kind: u16, src: &str) -> Vec<Subrecord> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let vars: Vec<(u32, &str, u8)> = c.variables.iter().map(|v| (v.index, v.name.as_str(), 1)).collect();
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    assert_eq!(refs.len(), c.refs.len(), "no reference variables here");
    unit(kind, &c.bytes, &vars, &refs)
}

fn scpt(table: &FunctionTable, fid: u32, kind: u16, src: &str) -> Vec<u8> {
    let name = src.lines().next().unwrap().trim_start_matches("scn ").to_string();
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(&name))], compiled(table, kind, src)].concat())
}

fn named(sig: &[u8; 4], fid: u32, name: &str, more: Vec<Subrecord>) -> Vec<u8> {
    record(sig, 0, fid, &[vec![sub(b"EDID", z(name))], more].concat())
}

fn scri(script: u32) -> Subrecord {
    sub(b"SCRI", script.to_le_bytes().to_vec())
}

fn placed(fid: u32, name: &str, base: u32) -> Vec<u8> {
    named(b"REFR", fid, name, vec![sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn plugin_bytes(table: &FunctionTable) -> Vec<u8> {
    let quest = |fid, name, script, on: u8| named(b"QUST", fid, name, vec![scri(script), sub(b"DATA", [vec![on, 0, 0, 0], 0.5f32.to_le_bytes().to_vec()].concat()), sub(b"QOBJ", 7i32.to_le_bytes().to_vec()), sub(b"NNAM", z("Work the panel."))]);
    let item_quest = |fid, name, script, delay: f32| named(b"QUST", fid, name, vec![scri(script), sub(b"DATA", [vec![1, 0, 0, 0], delay.to_le_bytes().to_vec()].concat())]);
    // A Script effect without a script, and a spell with it that lasts ten minutes.
    let effect = |fid, name| {
        let mut data = vec![0; 72];
        data[64..68].copy_from_slice(&(fnv_game::data::ARCHETYPE_SCRIPT as u32).to_le_bytes());
        named(b"MGEF", fid, name, vec![sub(b"DATA", data)])
    };
    let spell = |fid, name, effect| named(b"SPEL", fid, name, vec![sub(b"SPIT", u32s(&[0; 4])), sub(b"EFID", u32s(&[effect])), sub(b"EFIT", u32s(&[0, 0, 600, 0, u32::MAX]))]);
    let misc = |fid, name| named(b"MISC", fid, name, vec![sub(b"DATA", vec![0; 8])]);
    // GetQuestVariable (79) TQ.Setting == 0: listed until it is set.
    let unset = [&[0u8; 4][..], &0f32.to_le_bytes(), &79u32.to_le_bytes(), &QUEST.to_le_bytes(), &2u32.to_le_bytes(), &[0; 8]].concat();
    let term = [
        named(b"TERM", TERM, "TTerm", vec![sub(b"DNAM", vec![0, 2, 0, 0]), sub(b"ITXT", z("Settings")), sub(b"RNAM", z("")), sub(b"ANAM", vec![0]), sub(b"TNAM", SUBMENU.to_le_bytes().to_vec())]),
        named(
            b"TERM",
            SUBMENU,
            "TSubmenu",
            [
                vec![sub(b"DNAM", vec![0, 2, 0, 0]), sub(b"ITXT", z("Three")), sub(b"RNAM", z("Set to three.")), sub(b"ANAM", vec![0])],
                compiled(table, 0, PICK_SRC),
                vec![sub(b"CTDA", unset)],
            ]
            .concat(),
        ),
    ]
    .concat();
    let refs = [placed(PANEL_REF, "TPanelRef", PANEL), placed(LEVER_REF, "TLeverRef", LEVER), placed(TERM_REF, "TTermRef", TERM)].concat();
    let cells = [named(b"CELL", CELL, "TCell", vec![]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(
            b"MESG",
            &[named(b"MESG", NOPE, "TNope", vec![sub(b"DESC", z("Not yet.")), sub(b"DNAM", u32s(&[0]))]), named(b"MESG", SIP, "TSip", vec![sub(b"DESC", z("Gulp.")), sub(b"DNAM", u32s(&[0]))])].concat(),
        ),
        top(b"MGEF", &[effect(WET, "TWet"), effect(EASING, "TEasing")].concat()),
        top(b"SPEL", &[spell(DRINK, "TDrink", WET), spell(EASE, "TEase", EASING)].concat()),
        top(b"MISC", &[misc(FLASK, "TFlask"), misc(BAND, "TBand")].concat()),
        top(b"EXPL", &[named(b"EXPL", BLAST, "TBlast", vec![]), named(b"EXPL", OTHER_BLAST, "TOtherBlast", vec![])].concat()),
        top(b"AMMO", &named(b"AMMO", CHARGE, "TCharge", vec![])),
        top(b"WEAP", &named(b"WEAP", GUN, "TGun", vec![scri(S_GUN)])),
        top(b"ACTI", &[named(b"ACTI", MARK, "TMark", vec![scri(S_MARK)]), named(b"ACTI", PANEL, "TPanel", vec![scri(S_PANEL)]), named(b"ACTI", LEVER, "TLever", vec![scri(S_LEVER)])].concat()),
        top(b"NPC_", &named(b"NPC_", 0x7, "Player", vec![])),
        top(
            b"SCPT",
            &[
                scpt(table, S_QUEST, 1, QUEST_SRC),
                scpt(table, S_PROC, 1, PROC_SRC),
                scpt(table, S_GUN, 0, GUN_SRC),
                scpt(table, S_MARK, 0, MARK_SRC),
                scpt(table, S_PANEL, 0, PANEL_SRC),
                scpt(table, S_LEVER, 0, LEVER_SRC),
                scpt(table, S_FLASK, 1, FLASK_SRC),
                scpt(table, S_BAND, 1, BAND_SRC),
                scpt(table, S_TALLY, 1, TALLY_SRC),
                scpt(table, S_STAGE, 1, STAGE_SRC),
            ]
            .concat(),
        ),
        top(b"TERM", &term),
        top(
            b"QUST",
            &[
                quest(QUEST, "TQ", S_QUEST, 1),
                quest(PROC, "TProc", S_PROC, 0),
                item_quest(FLASK_QUEST, "TFlaskQuest", S_FLASK, 2.0),
                item_quest(BAND_QUEST, "TBandQuest", S_BAND, 0.5),
                item_quest(TALLY_QUEST, "TTallyQuest", S_TALLY, 0.5),
                item_quest(STAGE_QUEST, "TStageQuest", S_STAGE, 0.5),
            ]
            .concat(),
        ),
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
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let plugins = vec![Plugin::parse(&plugin_bytes(&table), "CoopQuestTools.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { frame_seconds: 0.5, ..GameConfig::default() });
    g.story_plugins = vec![0];
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL));
    g
}

fn guest(f: &Fixture, story: HostStory) -> Game<'_> {
    let mut g = game(f);
    g.coop_guest = true;
    g.world_logic_off = true;
    g.coop_host_story = story;
    g
}

/// The host, guest 1 beside its player.
fn host(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    let spot = g.space_pos(FormId(PANEL_REF)).expect("placed");
    g.party.spots.insert(1, spot);
    g
}

const Q: FormId = FormId(QUEST);

fn quest_var(g: &Game, name: &str) -> f64 {
    let i = QUEST_VARS.iter().position(|n| *n == name).unwrap() as u16 + 1;
    g.var(InstKey::Quest { quest: Q }, i).num()
}

fn set_var(g: &mut Game, name: &str, v: f64) {
    let i = QUEST_VARS.iter().position(|n| *n == name).unwrap() as u16 + 1;
    g.store(InstKey::Quest { quest: Q }, Some(FormId(S_QUEST)), i, Value::Num(v), "test", true);
}

fn count(g: &mut Game, item: u32) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, FormId(item)).unwrap()
}

fn give(g: &mut Game, item: u32, n: i32) {
    g.world.add_item(FormId::PLAYER_REF, FormId(item), n).unwrap();
}

fn ticks(g: &mut Game, n: usize) {
    (0..n).for_each(|_| g.tick());
}

/// How often the flask's message was shown.
fn sips(g: &Game) -> usize {
    g.events.iter().filter(|e| matches!(e.kind, EventKind::MessageShown { message: FormId(SIP), .. })).count()
}

/// Whether an effect of spell `spell` is on the player.
fn has_effect_of(g: &Game, spell: u32) -> bool {
    g.effects.iter().any(|e| e.target == FormId::PLAYER_REF && e.source == FormId(spell))
}

/// The host's story with the weapon set up.
fn set_up(f: &Fixture) -> HostStory {
    let mut h = host(f);
    set_var(&mut h, "Ready", 1.0);
    set_var(&mut h, "Setting", 3.0);
    h.story_view()
}

#[test]
fn the_patterns_are_found_in_the_scripts() {
    let f = fixture();
    let t = f.data.quest_tools();
    assert_eq!(t.procedures.iter().copied().collect::<Vec<_>>(), [FormId(PROC)]);
    assert_eq!(t.scripts.iter().copied().collect::<Vec<_>>(), [FormId(S_PROC), FormId(S_GUN), FormId(S_MARK)]);
    assert_eq!(t.blasts.iter().copied().collect::<Vec<_>>(), [FormId(BLAST)]);
    assert_eq!(t.supplies.iter().map(|s| (s.quest, s.items.iter().copied().collect::<Vec<_>>())).collect::<Vec<_>>(), [(Q, vec![FormId(CHARGE)])]);
    // Not the one that keeps a variable, nor the one that moves a quest.
    assert_eq!(t.item_quests.iter().copied().collect::<Vec<_>>(), [FormId(FLASK_QUEST), FormId(BAND_QUEST)]);
}

#[test]
fn an_item_a_quest_makes_work_does_so_for_the_guest_who_holds_it() {
    let f = fixture();
    let mut h = host(&f);
    give(&mut h, FLASK, 1);
    let mut g = guest(&f, h.story_view());
    ticks(&mut g, 3 * FLASK_FRAMES);
    assert_eq!(sips(&g), 0, "the host holds one, this player none");
    give(&mut g, FLASK, 1);
    ticks(&mut g, 3 * FLASK_FRAMES);
    assert_eq!(sips(&g), 3, "once per delay of its quest");
    assert!(has_effect_of(&g, DRINK));
    assert_eq!(count(&mut g, FLASK), 1);
    // The quests that are part of the story stay the host's.
    assert!(!has_effect_of(&g, EASE));
    assert_eq!(g.var(InstKey::Quest { quest: FormId(TALLY_QUEST) }, 1).num(), 0.0);
    assert!(g.quest_state(Q).stages_done.is_empty());
}

#[test]
fn a_held_item_works_once_per_hour_the_guest_waits() {
    let f = fixture();
    let mut g = guest(&f, host(&f).story_view());
    g.begin_rest(false, 2);
    g.run_quests_for_waited_hour(120.0);
    assert_eq!(sips(&g), 0, "it has none");
    give(&mut g, FLASK, 1);
    g.run_quests_for_waited_hour(120.0);
    assert_eq!(sips(&g), 1);
    g.run_quests_for_waited_hour(120.0);
    assert_eq!(sips(&g), 2);
    assert!(!has_effect_of(&g, EASE), "the story's quests stay the host's");
}

#[test]
fn an_item_such_a_quest_uses_up_is_the_guests_own_loss() {
    let f = fixture();
    let mut g = guest(&f, host(&f).story_view());
    give(&mut g, BAND, 2);
    ticks(&mut g, 30);
    assert!(has_effect_of(&g, EASE));
    assert_eq!(count(&mut g, BAND), 1, "one, while its effect lasts");
    assert!(g.coop_story.items.is_empty(), "not the host's story, which gives it back: {:?}", g.coop_story.items);
}

#[test]
fn a_guest_out_of_charges_is_supplied_by_its_own_count() {
    let f = fixture();
    let mut g = guest(&f, set_up(&f));
    ticks(&mut g, 30);
    assert_eq!(count(&mut g, CHARGE), 0, "it has no gun");
    give(&mut g, GUN, 1);
    ticks(&mut g, 12);
    assert_eq!(count(&mut g, CHARGE), 3);
    ticks(&mut g, 30);
    assert_eq!(count(&mut g, CHARGE), 3, "none while it has some");
    assert_eq!(quest_var(&g, "Ready"), 0.0, "its own quest is as it was");
}

#[test]
fn a_guest_gets_no_charges_before_the_host_has_set_the_weapon_up() {
    let f = fixture();
    let story = host(&f).story_view();
    let mut g = guest(&f, story);
    // Its own save's quest says so: it is the host's that counts.
    set_var(&mut g, "Ready", 1.0);
    set_var(&mut g, "Setting", 3.0);
    give(&mut g, GUN, 1);
    ticks(&mut g, 30);
    assert_eq!(count(&mut g, CHARGE), 0);
}

#[test]
fn a_guests_shot_runs_the_procedure_in_its_game_and_the_blast_in_the_hosts() {
    let f = fixture();
    let mut g = guest(&f, set_up(&f));
    give(&mut g, GUN, 1);
    ticks(&mut g, 12);
    assert_eq!(count(&mut g, CHARGE), 3);
    g.world.remove_item(FormId::PLAYER_REF, FormId(CHARGE), 3).unwrap();
    assert!(g.weapon_fired(FormId::PLAYER_REF, FormId(GUN)));
    ticks(&mut g, 6);
    let out = std::mem::take(&mut g.party.out);
    let [Request::Blast { explosion: FormId(BLAST), at }] = out[..] else { panic!("{out:?}") };
    assert!(!g.combat_requests.iter().any(|r| matches!(r, CombatRequest::Explode { .. })), "not in its own world");
    // One strike a day, each player by its own.
    ticks(&mut g, 30);
    assert_eq!(count(&mut g, CHARGE), 0, "this player struck today");
    let mut h = host(&f);
    assert!(h.explode_for_guest(1, FormId(BLAST), at));
    assert!(h.combat_requests.iter().any(|r| matches!(r, CombatRequest::Explode { explosion: FormId(BLAST), .. })));
    assert_eq!(quest_var(&h, "LastDay"), 0.0);
}

#[test]
fn a_returned_strike_creates_no_live_explosion() {
    let f = fixture();
    let mut h = host(&f);
    let at = h.party.spots[&1].1;
    h.explode_alone(FormId(BLAST), at);
    assert!(h.combat_requests.is_empty());
    let mut g = guest(&f, set_up(&f));
    let before = g.world.created().count();
    g.explode_alone(FormId(OTHER_BLAST), at);
    g.explode_alone(FormId(BLAST), [f32::NAN; 3]);
    assert!(g.combat_requests.is_empty());
    g.explode_alone(FormId(BLAST), at);
    assert_eq!(g.combat_requests.len(), 1);
    assert!(!matches!(g.combat_requests[0], CombatRequest::Explode { .. }));
    assert_eq!(g.world.created().count(), before);
}

#[test]
fn a_shot_before_the_host_set_the_weapon_up_does_nothing() {
    let f = fixture();
    let story = host(&f).story_view();
    let mut g = guest(&f, story);
    set_var(&mut g, "Ready", 1.0);
    give(&mut g, GUN, 1);
    assert!(g.weapon_fired(FormId::PLAYER_REF, FormId(GUN)));
    ticks(&mut g, 12);
    assert!(g.party.out.is_empty(), "{:?}", g.party.out);
}

#[test]
fn the_host_refuses_a_blast_of_no_such_weapon_too_far_or_of_an_unknown_player() {
    let f = fixture();
    let mut h = host(&f);
    let at = h.party.spots[&1].1;
    assert!(!h.explode_for_guest(1, FormId(OTHER_BLAST), at));
    assert!(!h.explode_for_guest(1, FormId(BLAST), [at[0] + 90_000.0, at[1], at[2]]));
    assert!(!h.explode_for_guest(2, FormId(BLAST), at));
    h.party.spots.get_mut(&1).unwrap().0 = FormId(0x999);
    assert!(!h.explode_for_guest(1, FormId(BLAST), at), "another place");
    assert!(h.combat_requests.is_empty());
}

#[test]
fn the_hosts_own_supply_is_not_handed_to_the_guests() {
    let f = fixture();
    let mut h = host(&f);
    h.coop_rewards.on = true;
    set_var(&mut h, "Ready", 1.0);
    set_var(&mut h, "Setting", 3.0);
    give(&mut h, GUN, 1);
    ticks(&mut h, 4);
    assert_eq!(count(&mut h, CHARGE), 3);
    assert!(!h.coop_rewards.gifts.iter().any(|x| x.item == FormId(CHARGE)), "{:?}", h.coop_rewards.gifts);
}

#[test]
fn a_guests_panel_is_run_by_the_host_whose_objective_it_asks() {
    let f = fixture();
    let none = BTreeMap::new();
    let mut h = host(&f);
    // Not shown yet on the host: the panel does nothing there.
    assert_eq!(h.party_activate(1, None, &none, FormId(PANEL_REF)), MenuReply { then: MenuThen::Done, items: vec![] });
    assert_eq!(quest_var(&h, "Ready"), 0.0);
    h.set_objective(Q, 7, Some(true), None);
    let mut g = guest(&f, h.story_view());
    g.party.remote = true;
    g.activate(FormId::PLAYER_REF, FormId(PANEL_REF), ActMode::Hand).unwrap();
    assert_eq!(std::mem::take(&mut g.party.out), [Request::Activate { reference: FormId(PANEL_REF) }]);
    assert_eq!(h.party_activate(1, None, &none, FormId(PANEL_REF)).then, MenuThen::Done);
    assert_eq!(quest_var(&h, "Ready"), 1.0, "the host's quest moved");
    assert_eq!(quest_var(&g, "Ready"), 0.0);
}

#[test]
fn a_panel_that_uses_itself_and_any_panel_without_party_mode_stay_the_guests_own() {
    let f = fixture();
    let mut h = host(&f);
    h.set_objective(Q, 7, Some(true), None);
    assert_eq!(h.party_activate(1, None, &BTreeMap::new(), FormId(LEVER_REF)), MenuReply::refused(Refusal::NotAvailable));
    let mut g = guest(&f, h.story_view());
    g.activate(FormId::PLAYER_REF, FormId(PANEL_REF), ActMode::Hand).unwrap();
    assert!(g.party.out.is_empty());
    assert_eq!(quest_var(&g, "Ready"), 0.0, "its own quest shows no objective");
    g.party.remote = true;
    g.activate(FormId::PLAYER_REF, FormId(LEVER_REF), ActMode::Hand).unwrap();
    assert!(g.party.out.is_empty());
}

#[test]
fn a_guests_terminal_lists_the_hosts_menu_and_its_pick_moves_the_hosts_quest() {
    let f = fixture();
    let none = BTreeMap::new();
    let (at, menu) = (FormId(TERM_REF), FormId(SUBMENU));
    let mut h = host(&f);
    let mut g = guest(&f, h.story_view());
    // The guest's own quest was set long ago.
    set_var(&mut g, "Setting", 3.0);
    assert!(terminal::items(&mut g, at, menu).is_empty(), "without Party mode its own");
    g.party.remote = true;
    assert_eq!(terminal::items(&mut g, at, menu), [0]);
    set_var(&mut g, "Setting", 0.0);
    let c = terminal::choose(&mut g, at, menu, 0).unwrap();
    assert_eq!((c.result.as_str(), c.back), ("Set to three.", true));
    assert_eq!(quest_var(&g, "Setting"), 0.0, "not run here");
    assert_eq!(std::mem::take(&mut g.party.out), [Request::Terminal { reference: at, base: menu, item: 0 }]);
    // The host runs it once: then its own menu lists it no more.
    assert_eq!(h.party_terminal(1, None, &none, at, menu, 0).then, MenuThen::Done);
    assert_eq!(quest_var(&h, "Setting"), 3.0);
    assert_eq!(h.party_terminal(1, None, &none, at, menu, 0), MenuReply::refused(Refusal::NotAvailable));
    g.coop_host_story = h.story_view();
    assert!(terminal::items(&mut g, at, menu).is_empty());
}

#[test]
fn the_host_refuses_a_pick_out_of_reach_or_of_a_menu_the_terminal_has_not() {
    let f = fixture();
    let none = BTreeMap::new();
    let mut h = host(&f);
    assert_eq!(h.party_terminal(1, None, &none, FormId(PANEL_REF), FormId(SUBMENU), 0), MenuReply::refused(Refusal::NotAvailable));
    assert_eq!(h.party_terminal(1, None, &none, FormId(TERM_REF), FormId(SUBMENU), 4), MenuReply::refused(Refusal::NotAvailable));
    h.party.spots.get_mut(&1).unwrap().1[0] += 5000.0;
    assert_eq!(h.party_terminal(1, None, &none, FormId(TERM_REF), FormId(SUBMENU), 0), MenuReply::refused(Refusal::OutOfReach));
    assert_eq!(quest_var(&h, "Setting"), 0.0);
}
