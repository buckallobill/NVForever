//! A co-op guest uses a device the host has unlocked (#9917), on a synthetic plugin built in
//! memory (no game data): the OnActivate block a guest runs by hand reads the host's value of
//! the device's own variables (`fnv_game::coop::HostStory`), and a talking activator whose
//! GameMode block activates itself gets to talk (`fnv_game::coop_services`). The scripts are
//! compiled from source by NVForever's compiler.

use crate::common::{group, record, sub, tes4, top, z};
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::HostStory;
use fnv_game::coop_services::PANEL_RUN;
use fnv_game::game::{ActMode, Game, GameConfig, InstKey};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarType};
use fnv_script::vm::Value;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL: u32 = 0x200;
/// A talking activator that, once unlocked, counts down a few frames after a use and then
/// activates itself for the player; an ordinary activator with the same script.
const PANEL_SCRIPT: u32 = 0x910;
const PANEL: u32 = 0x920;
const PANEL_REF: u32 = 0x320;
const TWIN: u32 = 0x921;
const TWIN_REF: u32 = 0x321;
/// A switch: each use turns it over.
const SWITCH_SCRIPT: u32 = 0x911;
const SWITCH: u32 = 0x922;
const SWITCH_REF: u32 = 0x322;
/// A talking activator whose countdown ends in a bare `Activate`.
const LIGHT_SCRIPT: u32 = 0x912;
const LIGHT: u32 = 0x923;
const LIGHT_REF: u32 = 0x323;
/// A talking activator whose GameMode activates another reference.
const OTHER_SCRIPT: u32 = 0x913;
const OTHER: u32 = 0x924;
const OTHER_REF: u32 = 0x324;
/// A talking activator that activates itself too, but whose MenuMode reads a box's button.
const BOX_SCRIPT: u32 = 0x916;
const BOX: u32 = 0x927;
const BOX_REF: u32 = 0x327;
/// An NPC that gives something once.
const GIVER_SCRIPT: u32 = 0x914;
const GIVER: u32 = 0x925;
const GIVER_REF: u32 = 0x325;
/// The script that names the others' variables, which is why the host sends them.
const READER_SCRIPT: u32 = 0x915;
const READER: u32 = 0x926;

const PANEL_SRC: &str = "scn TPanelScript\nshort unlocked\nshort seen\nshort framesLeft\nbegin OnActivate player\n  set seen to unlocked\n  if unlocked == 1\n    set framesLeft to 3\n  endif\nend\nbegin GameMode\n  if framesLeft > 0\n    set framesLeft to framesLeft - 1\n    if framesLeft == 0\n      Activate player\n    endif\n  endif\nend\n";
const SWITCH_SRC: &str = "scn TSwitchScript\nshort on\nshort seen\nbegin OnActivate player\n  set seen to on\n  set on to 1 - seen\nend\n";
const LIGHT_SRC: &str = "scn TLightScript\nshort framesLeft\nbegin OnActivate player\n  set framesLeft to 3\nend\nbegin GameMode\n  if framesLeft > 0\n    set framesLeft to framesLeft - 1\n    if framesLeft == 0\n      Activate\n    endif\n  endif\nend\n";
const OTHER_SRC: &str = "scn TOtherScript\nshort framesLeft\nbegin OnActivate player\n  set framesLeft to 3\nend\nbegin GameMode\n  if framesLeft > 0\n    set framesLeft to framesLeft - 1\n    if framesLeft == 0\n      TPanelREF.Activate player\n    endif\n  endif\nend\n";
const BOX_SRC: &str = "scn TBoxScript\nshort framesLeft\nshort button\nbegin OnActivate player\n  set framesLeft to 3\nend\nbegin GameMode\n  if framesLeft > 0\n    set framesLeft to framesLeft - 1\n    if framesLeft == 0\n      Activate\n    endif\n  endif\nend\nbegin MenuMode 1001\n  set button to GetButtonPressed\nend\n";
const GIVER_SRC: &str = "scn TGiverScript\nshort gave\nshort seen\nbegin OnActivate player\n  set seen to gave\nend\n";
const READER_SRC: &str = "scn TReaderScript\nshort n\nbegin OnActivate player\n  set n to TPanelREF.unlocked\n  set n to TSwitchREF.on\n  set n to TGiverREF.gave\nend\n";

const NAMES: &[(&str, u32)] = &[("player", 0x14), ("TPanelREF", PANEL_REF), ("TSwitchREF", SWITCH_REF), ("TGiverREF", GIVER_REF)];

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        if editor_id.eq_ignore_ascii_case("TGear") {
            return Some(FormInfo { form: 0x350, sig: *b"MISC" });
        }
        NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(editor_id)).map(|(_, f)| FormInfo { form: *f, sig: *b"REFR" })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        NAMES.iter().find(|(_, f)| *f == form).map(|(_, f)| FormInfo { form: *f, sig: *b"REFR" })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        NAMES.iter().find(|(_, f)| *f == form).map(|(n, _)| n.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, form: u32) -> Option<Vec<VarDecl>> {
        let name = match form {
            PANEL_REF => "unlocked",
            SWITCH_REF => "on",
            GIVER_REF => "gave",
            _ => return None,
        };
        Some(vec![VarDecl { index: 1, name: name.into(), ty: VarType::Int }])
    }
}

fn script(table: &FunctionTable, fid: u32, edid: &str, src: &str) -> Vec<u8> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let mut schr = vec![0u8; 4];
    schr.extend((c.refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend((c.variables.len() as u32).to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(1u16.to_le_bytes());
    let mut out = vec![sub(b"EDID", z(edid)), sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone()), sub(b"SCTX", src.as_bytes().to_vec())];
    for v in &c.variables {
        let mut slsd = v.index.to_le_bytes().to_vec();
        slsd.extend([0u8; 12]);
        slsd.push(u8::from(matches!(v.ty, VarType::Int)));
        slsd.extend([0u8; 7]);
        out.push(sub(b"SLSD", slsd));
        out.push(sub(b"SCVR", z(&v.name)));
    }
    out.extend(c.refs.iter().filter_map(|r| match r {
        RefSlot::Form(f) => Some(sub(b"SCRO", f.to_le_bytes().to_vec())),
        RefSlot::Local(i) => Some(sub(b"SCRV", i.to_le_bytes().to_vec())),
        _ => None,
    }));
    record(b"SCPT", 0, fid, &out)
}

fn plugin(table: &FunctionTable, panel: &str) -> Vec<u8> {
    let scpt = [
        script(table, PANEL_SCRIPT, "TPanelScript", panel),
        script(table, SWITCH_SCRIPT, "TSwitchScript", SWITCH_SRC),
        script(table, LIGHT_SCRIPT, "TLightScript", LIGHT_SRC),
        script(table, OTHER_SCRIPT, "TOtherScript", OTHER_SRC),
        script(table, BOX_SCRIPT, "TBoxScript", BOX_SRC),
        script(table, GIVER_SCRIPT, "TGiverScript", GIVER_SRC),
        script(table, READER_SCRIPT, "TReaderScript", READER_SRC),
    ]
    .concat();
    let base = |sig: &[u8; 4], id: u32, edid: &str, script: u32| record(sig, 0, id, &[sub(b"EDID", z(edid)), sub(b"SCRI", script.to_le_bytes().to_vec())]);
    let place = |sig: &[u8; 4], id: u32, edid: &str, base: u32| {
        let subs: [Subrecord; 3] = [sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])];
        record(sig, 0, id, &subs)
    };
    let placed = [
        place(b"REFR", PANEL_REF, "TPanelREF", PANEL),
        place(b"REFR", TWIN_REF, "TTwinREF", TWIN),
        place(b"REFR", SWITCH_REF, "TSwitchREF", SWITCH),
        place(b"REFR", LIGHT_REF, "TLightREF", LIGHT),
        place(b"REFR", OTHER_REF, "TOtherREF", OTHER),
        place(b"REFR", BOX_REF, "TBoxREF", BOX),
        place(b"ACHR", GIVER_REF, "TGiverREF", GIVER),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &placed));
    [
        tes4(),
        top(b"MISC", &record(b"MISC", 0, 0x350, &[sub(b"EDID", z("TGear"))])),
        top(b"NPC_", &[record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), base(b"NPC_", GIVER, "TGiver", GIVER_SCRIPT)].concat()),
        top(b"SCPT", &scpt),
        top(b"ACTI", &[base(b"ACTI", TWIN, "TTwin", PANEL_SCRIPT), base(b"ACTI", SWITCH, "TSwitch", SWITCH_SCRIPT), base(b"ACTI", READER, "TReader", READER_SCRIPT)].concat()),
        top(b"TACT", &[base(b"TACT", PANEL, "TPanel", PANEL_SCRIPT), base(b"TACT", LIGHT, "TLight", LIGHT_SCRIPT), base(b"TACT", OTHER, "TOther", OTHER_SCRIPT), base(b"TACT", BOX, "TBox", BOX_SCRIPT)].concat()),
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
    with_panel(PANEL_SRC)
}

fn with_panel(panel: &str) -> Fixture {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let bytes = plugin(&table, panel);
    let plugins = vec![Plugin::parse(&bytes, "Unlocks.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture, guest: bool) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.coop_guest = guest;
    g
}

fn ix(f: &Fixture, script: u32, name: &str) -> u16 {
    f.data.script(FormId(script)).and_then(|s| s.var_index(name)).unwrap_or_else(|| panic!("{name}"))
}

/// Set variable `name` of `r` in this game, as its own save has it.
fn put(f: &Fixture, g: &mut Game, r: u32, script: u32, name: &str, v: f64) {
    g.store(InstKey::Ref { reference: FormId(r) }, Some(FormId(script)), ix(f, script, name), Value::Num(v), "test", true);
}

fn var(f: &Fixture, g: &Game, r: u32, script: u32, name: &str) -> f64 {
    g.var(InstKey::Ref { reference: FormId(r) }, ix(f, script, name)).num()
}

/// The host's story with these (reference, script, variable, value).
fn hosts(f: &Fixture, set: &[(u32, u32, &str, f64)]) -> HostStory {
    let mut host = game(f, false);
    for &(r, s, name, v) in set {
        put(f, &mut host, r, s, name, v);
    }
    host.story_view()
}

/// The player uses `r` by hand; what its script read (`seen`).
fn use_it(f: &Fixture, g: &mut Game, r: u32, script: u32) -> f64 {
    g.activate(FormId::PLAYER_REF, FormId(r), ActMode::Hand).unwrap();
    var(f, g, r, script, "seen")
}

#[test]
fn a_device_the_host_unlocked_is_unlocked_for_the_guest_who_uses_it() {
    let f = fixture();
    let story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0)]);
    assert_eq!(story.vars.get(&(FormId(PANEL_REF), ix(&f, PANEL_SCRIPT, "unlocked"))), Some(&Value::Num(1.0)), "the host sends it: another script names it");
    let mut g = game(&f, true);
    assert_eq!(use_it(&f, &mut g, PANEL_REF, PANEL_SCRIPT), 0.0, "before the host's story comes: its own");
    g.coop_host_story = story.clone();
    assert_eq!(use_it(&f, &mut g, PANEL_REF, PANEL_SCRIPT), 1.0);
    assert_eq!(var(&f, &g, PANEL_REF, PANEL_SCRIPT, "unlocked"), 0.0, "read, not written: its own save keeps its own");
    // The same script on a reference no script names: the host sends nothing, its own is read.
    assert_eq!(use_it(&f, &mut g, TWIN_REF, PANEL_SCRIPT), 0.0);
    // A game that is no guest reads its own.
    let mut solo = game(&f, false);
    solo.coop_host_story = story;
    assert_eq!(use_it(&f, &mut solo, PANEL_REF, PANEL_SCRIPT), 0.0);
}

#[test]
fn only_the_guests_own_hand_reads_the_hosts_value_and_never_of_an_actor() {
    let f = fixture();
    let mut g = game(&f, true);
    g.coop_host_story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0), (GIVER_REF, GIVER_SCRIPT, "gave", 1.0)]);
    // A script's activation that runs the block is not the player's hand.
    g.activate(FormId::PLAYER_REF, FormId(PANEL_REF), ActMode::Block).unwrap();
    assert_eq!(var(&f, &g, PANEL_REF, PANEL_SCRIPT, "seen"), 0.0);
    // The host got the giver's gift; this player has not.
    assert_eq!(use_it(&f, &mut g, GIVER_REF, GIVER_SCRIPT), 0.0);
}

#[test]
fn a_guests_own_write_counts_until_the_hosts_value_changes() {
    let f = fixture();
    let on = (FormId(SWITCH_REF), ix(&f, SWITCH_SCRIPT, "on"));
    let mut g = game(&f, true);
    g.coop_host_story = hosts(&f, &[(SWITCH_REF, SWITCH_SCRIPT, "on", 1.0)]);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 1.0, "on, as the host has it");
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0, "off, as this guest left it");
    assert_eq!(var(&f, &g, SWITCH_REF, SWITCH_SCRIPT, "on"), 1.0);
    // The host turns it off: that is the news, whatever the guest did before.
    g.coop_host_story.vars.insert(on, Value::Num(0.0));
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0);
}

#[test]
fn a_host_value_that_changed_and_went_back_does_not_bring_the_guests_old_one_back() {
    let f = fixture();
    let on = (FormId(SWITCH_REF), ix(&f, SWITCH_SCRIPT, "on"));
    let apply = |g: &mut Game, v| {
        g.coop_host_story.vars.insert(on, Value::Num(v));
    };
    // A repeated page leaves the guest's own write in effect at the next use.
    let mut g = wrote_on_the_switch(&f);
    g.coop_apply_story_pages([0.0], apply);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 1.0);
    // The guest receives both changes in the same frame, before using the switch again.
    let mut g = wrote_on_the_switch(&f);
    g.coop_apply_story_pages([1.0, 0.0], apply);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0, "off, as the host left it");
    // The same two pages on separate frames have the same effect.
    let mut g = wrote_on_the_switch(&f);
    g.coop_apply_story_pages([1.0], apply);
    g.coop_apply_story_pages([0.0], apply);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0);
}

/// A guest's game that wrote on the switch itself, against a host that has it off.
fn wrote_on_the_switch(f: &Fixture) -> Game<'_> {
    let mut g = game(f, true);
    g.coop_host_story = hosts(f, &[]);
    assert_eq!(use_it(f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0);
    assert_eq!(var(f, &g, SWITCH_REF, SWITCH_SCRIPT, "on"), 1.0);
    g
}

#[test]
fn leaving_forgets_what_the_guest_wrote() {
    let f = fixture();
    let mut g = wrote_on_the_switch(&f);
    // Nothing else of the host's is left: the note alone is a reason to forget.
    g.coop_host_story = HostStory::default();
    assert!(g.coop_holds_host_story());
    g.coop_forget_host_quests();
    assert!(!g.coop_holds_host_story());
    // The next host has it off too: that is what counts, not the last game's write.
    g.coop_host_story = hosts(&f, &[]);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0);
}

#[test]
fn loading_a_save_forgets_what_the_guest_wrote() {
    let f = fixture();
    let saved = wrote_on_the_switch(&f).snapshot();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    let mut g = Game::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
    g.coop_guest = true;
    assert_eq!(var(&f, &g, SWITCH_REF, SWITCH_SCRIPT, "on"), 1.0, "the save has it");
    g.coop_host_story = hosts(&f, &[]);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0, "the host's counts again");
}

#[test]
fn a_write_before_the_hosts_first_word_stays_only_if_the_host_changed_nothing() {
    let f = fixture();
    // Turned on here, and the host's first word is that it never was: the guest's stays.
    let mut g = game(&f, true);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 0.0);
    g.coop_host_story = hosts(&f, &[]);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 1.0);
    // Turned on and off here, and the host has it on: the host's.
    let mut g = game(&f, true);
    use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT);
    use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT);
    assert_eq!(var(&f, &g, SWITCH_REF, SWITCH_SCRIPT, "on"), 0.0);
    g.coop_host_story = hosts(&f, &[(SWITCH_REF, SWITCH_SCRIPT, "on", 1.0)]);
    assert_eq!(use_it(&f, &mut g, SWITCH_REF, SWITCH_SCRIPT), 1.0);
}

#[test]
fn a_device_only_the_guests_own_save_unlocked_is_locked_in_the_hosts_world() {
    let f = fixture();
    let mut g = game(&f, true);
    g.world_logic_off = true;
    put(&f, &mut g, PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0);
    g.coop_host_story = hosts(&f, &[]);
    assert_eq!(g.coop_host_story.vars.get(&(FormId(PANEL_REF), ix(&f, PANEL_SCRIPT, "unlocked"))), Some(&Value::Num(0.0)), "the host sends its 0");
    assert!(talk_frames(&mut g, PANEL_REF).is_empty(), "locked: no talk opens");
    assert_eq!(var(&f, &g, PANEL_REF, PANEL_SCRIPT, "seen"), 0.0);
    assert_eq!(var(&f, &g, PANEL_REF, PANEL_SCRIPT, "unlocked"), 1.0, "its own save keeps its own");
}

/// Every talk from this hand use through the first tick after the grant expires.
fn talk_frames(g: &mut Game, r: u32) -> Vec<u64> {
    let (start, from) = (g.frame, g.events.len());
    g.activate(FormId::PLAYER_REF, FormId(r), ActMode::Hand).unwrap();
    assert_eq!(g.guest_own_refs.get(&FormId(r)), Some(&PANEL_RUN));
    let frames = (f64::from(PANEL_RUN) / g.cfg.frame_seconds).ceil() as usize;
    for _ in 0..frames {
        g.tick();
    }
    // The countdown uses f32 and can take one extra tick to reach zero.
    if g.guest_own_refs.contains_key(&FormId(r)) {
        g.tick();
    }
    assert!(!g.guest_own_refs.contains_key(&FormId(r)), "the grant expired");
    g.tick();
    g.events[from..].iter().filter_map(|e| match &e.kind {
        EventKind::Activated { reference, by, outcome: Some(o) }
            if *reference == FormId(r) && *by == FormId::PLAYER_REF && o["result"] == "talk" => Some(e.frame - start),
        _ => None,
    }).collect()
}

#[test]
fn a_delayed_talk_does_not_authorize_a_world_inventory_wipe() {
    let src = PANEL_SRC.replace("begin GameMode", "begin GameMode\n  player.RemoveAllItems");
    let f = with_panel(&src);
    let mut g = game(&f, true);
    g.world_logic_off = true;
    g.coop_host_story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0)]);
    assert_eq!(use_it(&f, &mut g, PANEL_REF, PANEL_SCRIPT), 1.0);
    assert!(!g.guest_own_refs.contains_key(&FormId(PANEL_REF)));
    assert!(fixture().data.script(FormId(PANEL_SCRIPT)).unwrap().game_mode_activates_itself());
}

#[test]
fn a_panel_that_drops_player_gear_gets_no_local_run() {
    let src = PANEL_SRC.replace("begin GameMode", "begin GameMode\n  player.Drop TGear 1");
    let f = with_panel(&src);
    let mut g = game(&f, true);
    g.world_logic_off = true;
    g.coop_host_story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0)]);
    assert_eq!(use_it(&f, &mut g, PANEL_REF, PANEL_SCRIPT), 1.0);
    assert!(!g.guest_own_refs.contains_key(&FormId(PANEL_REF)));
}

#[test]
fn a_local_target_can_be_the_player_when_the_panel_runs() {
    let src = PANEL_SRC.replace("short framesLeft", "short framesLeft\nref recipient")
        .replace("begin GameMode", "begin GameMode\n  set recipient to player\n  recipient.RemoveAllItems");
    let f = with_panel(&src);
    let mut g = game(&f, true);
    g.world_logic_off = true;
    g.coop_host_story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0)]);
    assert_eq!(use_it(&f, &mut g, PANEL_REF, PANEL_SCRIPT), 1.0);
    assert!(!g.guest_own_refs.contains_key(&FormId(PANEL_REF)));
}

#[test]
fn a_zero_flag_runs_the_default_action_but_a_nonzero_or_variable_flag_gets_no_grant() {
    let (before, after) = PANEL_SRC.rsplit_once("Activate player").unwrap();
    for (flag, granted) in [("0", true), ("0.0", true), ("1", false), ("framesLeft", false)] {
        let f = with_panel(&format!("{before}Activate player {flag}{after}"));
        assert_eq!(f.data.script(FormId(PANEL_SCRIPT)).unwrap().game_mode_activates_itself(), granted, "flag {flag}");
        let mut g = game(&f, true);
        g.world_logic_off = true;
        g.coop_host_story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0)]);
        if granted {
            assert_eq!(talk_frames(&mut g, PANEL_REF), [3]);
        } else {
            g.activate(FormId::PLAYER_REF, FormId(PANEL_REF), ActMode::Hand).unwrap();
            assert!(!g.guest_own_refs.contains_key(&FormId(PANEL_REF)), "flag {flag}");
        }
    }
}

#[test]
fn a_talking_activator_that_activates_itself_talks_to_the_guest_who_used_it() {
    let f = fixture();
    let shape = |s: u32| f.data.script(FormId(s)).unwrap().game_mode_activates_itself();
    assert!(shape(PANEL_SCRIPT) && shape(LIGHT_SCRIPT), "`Activate player` and a bare `Activate`");
    assert!(!shape(OTHER_SCRIPT) && !shape(SWITCH_SCRIPT), "another reference's Activate, and none");
    assert!(!shape(BOX_SCRIPT), "one that reads a box's button");
    let guest = || {
        let mut g = game(&f, true);
        g.world_logic_off = true;
        g.coop_host_story = hosts(&f, &[(PANEL_REF, PANEL_SCRIPT, "unlocked", 1.0)]);
        g
    };
    for (r, script) in [(PANEL_REF, PANEL_SCRIPT), (LIGHT_REF, LIGHT_SCRIPT)] {
        let mut g = guest();
        let frames = talk_frames(&mut g, r);
        assert_eq!(frames.len(), 1, "script 0x{script:X} talked on frames {frames:?}");
        assert!(frames[0] <= 60, "the first talk came within a second");
    }
    // The same script on an ordinary activator, a talking one that activates another
    // reference, and one that asks with a box: the host's world's, as before.
    let mut g = guest();
    for r in [TWIN_REF, OTHER_REF, BOX_REF] {
        g.activate(FormId::PLAYER_REF, FormId(r), ActMode::Hand).unwrap();
        assert!(!g.guest_own_refs.contains_key(&FormId(r)));
    }
    // No guest: nothing is granted.
    let mut host = game(&f, false);
    host.activate(FormId::PLAYER_REF, FormId(PANEL_REF), ActMode::Hand).unwrap();
    assert!(host.guest_own_refs.is_empty());
}
