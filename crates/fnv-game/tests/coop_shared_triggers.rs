//! The triggers that only set the world up, which every co-op player sets off for all
//! (`fnv_game::Game::coop_shared_triggers`, docs/spec-notes/coop-guest-first-triggers.md):
//! which scripts are picked, what a guest's step into one does, and what it must not do to
//! the host's player. A synthetic plugin built in memory, its scripts compiled from source
//! at load; no game data.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::CoopNotice;
use fnv_game::game::{event, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeSet;

const HOST_CELL: u32 = 0x200;
const GUEST_CELL: u32 = 0x201;
const QUEST: u32 = 0x310;
const S_QUEST: u32 = 0x311;
const PERK: u32 = 0x320;
const MESSAGE: u32 = 0x331;
const B_PLAIN: u32 = 0x3F0;
const R_SPAWN: u32 = 0x3F1;
const R_STORY_PERSON: u32 = 0x3F2;
const R_LINKED: u32 = 0x3F3;
const R_LINKED_STORY: u32 = 0x3F4;

/// A trigger of the plugin: script `S + i`, base `B + i`, reference `R + i`.
const S: u32 = 0x900;
const B: u32 = 0xA00;
const R: u32 = 0xB00;
const SETUP: u32 = 0;
const STORY: u32 = 1;
const MOVES_PLAYER: u32 = 2;
const CONTROLS: u32 = 3;
const ACTS_ON_WHO: u32 = 4;
const ASKS_WHO: u32 = 5;
const NAMED: u32 = 6;
const LINKED: u32 = 7;
const TELLS_STORY: u32 = 8;
const TELLS_QUIET: u32 = 9;
const KEEPS_PLAYER: u32 = 10;
const PERK_ON_WHO: u32 = 11;
const TALKS: u32 = 12;
const TOLD: u32 = 13;
const COUNTED: u32 = 14;
const HOLDS: u32 = 15;
const HOLDS_QUIET: u32 = 16;
const HOLDS_ANY: u32 = 17;
const PARENT: u32 = 18;
const LINKED_ON: u32 = 19;
const PLACES: u32 = 20;
const PACKAGE_ENDS: u32 = 21;
const READ_BY_STORY: u32 = 22;
const TELLS_READ: u32 = 23;
const SHOWS_BOX: u32 = 24;
const SHOWS_BUTTONS: u32 = 25;
const SHOWS_COUNT: u32 = 26;
const PLACES_WALKER: u32 = 27;
const PERK_AMBUSH: u32 = 28;
const BOX: u32 = 0x332;
const BUTTONS: u32 = 0x333;
const COUNTS: u32 = 0x334;
/// Actors: one whose death its script counts for the quest, one brought in with a marker,
/// one linked from the linked one, and one with a package that ends with a stage.
const S_COUNTED: u32 = 0x980;
const B_COUNTED: u32 = 0x3E0;
const R_COUNTED: u32 = 0x3E1;
const R_MARKER: u32 = 0x3E2;
const R_CHILD: u32 = 0x3E3;
const B_WALKER: u32 = 0x3E4;
const R_WALKER: u32 = 0x3E5;
const PACKAGE: u32 = 0x3E6;
const R_CHAIN: u32 = 0x3E7;
const B_MARKER: u32 = 0x3E8;

/// Each trigger's editor ID stem and source. `iRuns` counts its runs, `iOuts` its leaves.
const TRIGGERS: [(&str, &str); 29] = [
    ("Setup", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nTestSpawnRef.Enable\nShowMessage TestMessage\nend\nbegin OnTriggerLeave player\nset iOuts to iOuts + 1\nend\n"),
    ("Story", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nTestSpawnRef.Enable\nSetStage TestQuest 10\nend\n"),
    ("MovesPlayer", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nplayer.MoveTo TestSpawnRef\nend\n"),
    ("Controls", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nDisablePlayerControls\nend\n"),
    ("ActsOnWho", "ref rWho\nbegin OnTriggerEnter\nset rWho to GetActionRef\nrWho.MoveTo TestSpawnRef\nend\n"),
    ("AsksWho", "begin OnTriggerEnter\nif IsActionRef player\nset iRuns to iRuns + 1\nendif\nend\n"),
    ("Named", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nTestStoryPersonRef.Disable\nend\n"),
    ("Linked", "ref rLink\nbegin OnTriggerEnter player\nset rLink to GetLinkedRef\nrLink.Enable\nend\n"),
    ("TellsStory", "begin OnTriggerEnter player\nset TestStoryRef.iRuns to 5\nend\n"),
    ("TellsQuiet", "begin OnTriggerEnter player\nset TestSetupRef.iRuns to 5\nend\n"),
    ("KeepsPlayer", "ref rWho\nbegin OnTriggerEnter player\nset rWho to player\nrWho.MoveTo TestSpawnRef\nend\n"),
    ("PerkOnWho", "ref rWho\nbegin OnTriggerEnter player\nif player.HasPerk TestTrait\nset iRuns to iRuns + 1\nset rWho to GetActionRef\nrWho.MoveTo TestSpawnRef\nendif\nend\n"),
    ("Talks", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nTestSpawnRef.StartConversation player\nend\n"),
    ("Told", "begin OnTriggerEnter player\nset iRuns to iRuns + 1\nTestSpawnRef.Enable\nend\n"),
    ("EnablesCounted", "begin OnTriggerEnter player\nTestCountedRef.Enable\nend\n"),
    ("Holds", "ref rWho\nbegin OnTriggerEnter player\nset rWho to TestStoryPersonRef\nrWho.Disable\nend\n"),
    ("HoldsQuiet", "ref rWho\nbegin OnTriggerEnter player\nset rWho to TestSpawnRef\nrWho.Enable\nend\n"),
    ("HoldsAny", "ref rWho\nbegin OnTriggerEnter player\nrWho.Disable\nend\n"),
    ("Parent", "begin OnTriggerEnter player\nTestMarkerRef.Enable\nend\n"),
    ("LinkedOn", "ref rLink\nbegin OnTriggerEnter player\nset rLink to GetLinkedRef\nset rLink to rLink.GetLinkedRef\nrLink.Enable\nend\n"),
    ("Places", "begin OnTriggerEnter player\nPlaceAtMe TestCounted 1\nend\n"),
    ("PackageEnds", "begin OnTriggerEnter player\nTestWalkerRef.Enable\nend\n"),
    ("ReadByStory", "begin OnTriggerEnter player\nset iRuns to 1\nend\n"),
    ("TellsRead", "begin OnTriggerEnter player\nset TestReadByStoryRef.iOuts to 1\nend\n"),
    ("ShowsBox", "begin OnTriggerEnter player\nShowMessage TestBox\nDisable\nend\n"),
    ("ShowsButtons", "begin OnTriggerEnter player\nShowMessage TestButtons\nDisable\nend\n"),
    ("ShowsCount", "begin OnTriggerEnter player\nShowMessage TestCounts iRuns\nDisable\nend\n"),
    ("PlacesWalker", "begin OnTriggerEnter player\nPlaceAtMe TestWalker 1\nend\n"),
    ("PerkAmbush", "begin OnTriggerEnter player\nif player.HasPerk TestTrait\nTestSpawnRef.Enable\nTestWalkerRef.Enable\nendif\nend\nbegin OnTriggerLeave player\nset iOuts to iOuts + 1\nend\n"),
];

/// A script compiled from its source at load (it declares a string variable, which makes
/// the build compile it), with two counters other scripts and the tests can name.
fn source_script(fid: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[(1, "sSource", 0), (2, "iRuns", 1), (3, "iOuts", 1)], &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\nshort iRuns\nshort iOuts\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn npc(fid: u32, edid: &str) -> Vec<u8> {
    npc_with(fid, edid, &[])
}

/// An NPC with more subrecords (its script, its packages).
fn npc_with(fid: u32, edid: &str, more: &[fnv_esm::raw::Subrecord]) -> Vec<u8> {
    let mut acbs = 0u32.to_le_bytes().to_vec();
    acbs.extend([0u8; 16]);
    acbs.extend(0i16.to_le_bytes());
    acbs.extend(0u16.to_le_bytes());
    let subs = vec![sub(b"EDID", z(edid)), sub(b"ACBS", acbs), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())];
    record(b"NPC_", 0, fid, &[subs, more.to_vec()].concat())
}

fn placed(sig: &[u8; 4], flags: u32, fid: u32, edid: &str, base: u32, link: Option<u32>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec())];
    subs.extend(link.map(|l| sub(b"XLKR", l.to_le_bytes().to_vec())));
    subs.push(sub(b"DATA", [fid as f32, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect()));
    record(sig, flags, fid, &subs)
}

/// An actor that is enabled with `parent`.
fn child(fid: u32, edid: &str, base: u32, parent: u32) -> Vec<u8> {
    let xesp = [parent.to_le_bytes().to_vec(), vec![0; 4]].concat();
    record(b"ACHR", 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"XESP", xesp), sub(b"DATA", vec![0; 24])])
}

fn cell(id: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    let rec = record(b"CELL", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![1])]);
    [rec, group(id.to_le_bytes(), 6, &group(id.to_le_bytes(), 9, refs))].concat()
}

fn plugin_bytes() -> Vec<u8> {
    /// A placed reference's "initially disabled" record flag.
    const OFF: u32 = 0x800;
    let mut scripts = source_script(S_QUEST, "TestQuestScript", "begin GameMode\nif TestStoryPersonRef.GetDead\nset iRuns to 1\nendif\nif TestLinkedStoryRef.GetDisabled\nset iRuns to 2\nendif\nif TestToldRef.GetDisabled\nset iRuns to 3\nendif\nend\n");
    // Not the quest's own script: an actor's, which counts its death for the quest and reads
    // what a trigger noted.
    scripts.extend(source_script(S_COUNTED, "TestCountedScript", "begin OnDeath\nif TestReadByStoryRef.iRuns\nset TestQuest.iRuns to TestQuest.iRuns + 1\nendif\nend\n"));
    let mut actis = Vec::new();
    let mut refs = [
        placed(b"ACHR", OFF, R_SPAWN, "TestSpawnRef", B_PLAIN, None),
        placed(b"ACHR", 0, R_STORY_PERSON, "TestStoryPersonRef", B_PLAIN, None),
        placed(b"ACHR", OFF, R_LINKED, "TestLinkedRef", B_PLAIN, None),
        placed(b"ACHR", OFF, R_LINKED_STORY, "TestLinkedStoryRef", B_PLAIN, None),
        placed(b"ACHR", OFF, R_COUNTED, "TestCountedRef", B_COUNTED, None),
        placed(b"REFR", OFF, R_MARKER, "TestMarkerRef", B_MARKER, None),
        child(R_CHILD, "TestChildRef", B_COUNTED, R_MARKER),
        placed(b"ACHR", OFF, R_WALKER, "TestWalkerRef", B_WALKER, None),
        placed(b"ACHR", OFF, R_CHAIN, "TestChainRef", B_PLAIN, Some(R_STORY_PERSON)),
        // The linking script again, on a trigger linked to somebody of the story's.
        placed(b"REFR", 0, R + 0x20, "TestLinkedToStoryRef", B + LINKED, Some(R_LINKED_STORY)),
    ]
    .concat();
    for (i, (name, source)) in (0u32..).zip(TRIGGERS) {
        scripts.extend(source_script(S + i, &format!("Test{name}Script"), source));
        actis.extend(record(b"ACTI", 0, B + i, &[sub(b"EDID", z(&format!("Test{name}"))), sub(b"SCRI", (S + i).to_le_bytes().to_vec())]));
        refs.extend(placed(b"REFR", 0, R + i, &format!("Test{name}Ref"), B + i, match i {
            LINKED => Some(R_LINKED),
            LINKED_ON => Some(R_CHAIN),
            _ => None,
        }));
    }
    let quest = record(b"QUST", 0, QUEST, &[sub(b"EDID", z("TestQuest")), sub(b"SCRI", S_QUEST.to_le_bytes().to_vec()), sub(b"DATA", [vec![0, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat())]);
    let message = record(b"MESG", 0, MESSAGE, &[sub(b"EDID", z("TestMessage")), sub(b"DESC", z("...")), sub(b"DNAM", 0u32.to_le_bytes().to_vec()), sub(b"TNAM", 4u32.to_le_bytes().to_vec())]);
    let more = [
        record(b"MESG", 0, BOX, &[sub(b"EDID", z("TestBox")), sub(b"DESC", z("...")), sub(b"DNAM", 1u32.to_le_bytes().to_vec())]),
        record(b"MESG", 0, BUTTONS, &[sub(b"EDID", z("TestButtons")), sub(b"DESC", z("...")), sub(b"DNAM", 0u32.to_le_bytes().to_vec()), sub(b"ITXT", z("Yes")), sub(b"ITXT", z("No"))]),
        record(b"MESG", 0, COUNTS, &[sub(b"EDID", z("TestCounts")), sub(b"DESC", z("%.0f")), sub(b"DNAM", 0u32.to_le_bytes().to_vec())]),
    ]
    .concat();
    let message = [message, more].concat();
    let counted = npc_with(B_COUNTED, "TestCounted", &[sub(b"SCRI", S_COUNTED.to_le_bytes().to_vec())]);
    let walker = npc_with(B_WALKER, "TestWalker", &[sub(b"PKID", PACKAGE.to_le_bytes().to_vec())]);
    // On its end, SetStage TestQuest 10.
    let ends = st(0x1039, &[le16(2), vec![b'r'], le16(1), vec![b'n'], 10i32.to_le_bytes().to_vec()].concat());
    actis.extend(record(b"ACTI", 0, B_MARKER, &[sub(b"EDID", z("TestMarker"))]));
    let package = record(b"PACK", 0, PACKAGE, &[vec![sub(b"EDID", z("TestPackage")), sub(b"PKDT", vec![0u8; 12]), sub(b"POEA", Vec::new())], unit(0, &ends, &[], &[QUEST])].concat());
    let cells = [cell(HOST_CELL, "TestHostCell", &[]), cell(GUEST_CELL, "TestGuestCell", &refs)].concat();
    [
        tes4(),
        top(b"PERK", &record(b"PERK", 0, PERK, &[sub(b"EDID", z("TestTrait")), sub(b"DATA", vec![1, 1, 1, 1, 0])])),
        top(b"MESG", &message),
        top(b"NPC_", &[npc(0x7, "Player"), npc(B_PLAIN, "TestPerson"), counted, walker].concat()),
        top(b"PACK", &package),
        top(b"ACTI", &actis),
        top(b"SCPT", &scripts),
        top(b"QUST", &quest),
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
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopSharedTriggers.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

/// The host's game in its own cell, a guest's stand-in alone in the other one.
fn host_game(f: &Fixture) -> (Game<'_>, FormId) {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.set_actor_place(FormId::PLAYER_REF, Some(FormId(HOST_CELL)), [0.0; 3], 0.0).unwrap();
    g.player_entered(Some(FormId(HOST_CELL)));
    let guest = g.world.place(FormId::PLAYER_BASE, Some(FormId(GUEST_CELL)), [250.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    g.coop_actors.insert(guest, "P2".into());
    g.set_coop_cells(BTreeSet::from([FormId(GUEST_CELL)]));
    (g, guest)
}

/// `who` steps into trigger `i` (or out of it), as the engine reports it.
fn steps(g: &mut Game, i: u32, ev: u16, who: FormId) {
    g.ref_event(FormId(R + i), ev, Some(Value::Ref(who.0)), Some(who));
}

fn count(g: &Game, i: u32, name: &str) -> f64 {
    // Never written: no instance yet, 0.
    g.ref_var_named(FormId(R + i), name).unwrap_or(0.0)
}

fn player_cell(g: &Game) -> Option<FormId> {
    g.cell_of(FormId::PLAYER_REF)
}

#[test]
fn a_perk_ambush_does_not_turn_a_guest_exit_into_the_hosts() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    let t = FormId(R + PERK_AMBUSH);
    assert!(g.coop_encounter(t) && g.coop_perk_trigger(t));
    assert!(g.trigger_admits(t, guest, false) && !g.coop_shared_trigger(t));
    steps(&mut g, PERK_AMBUSH, event::ON_TRIGGER_ENTER, guest);
    steps(&mut g, PERK_AMBUSH, event::ON_TRIGGER_LEAVE, guest);
    assert_eq!(count(&g, PERK_AMBUSH, "iOuts"), 0.0);
    steps(&mut g, PERK_AMBUSH, event::ON_TRIGGER_LEAVE, FormId::PLAYER_REF);
    assert_eq!(count(&g, PERK_AMBUSH, "iOuts"), 1.0);
}

#[test]
fn the_triggers_any_player_sets_off_are_picked_by_what_their_scripts_do() {
    let f = fixture();
    let (g, guest) = host_game(&f);
    let found = g.coop_shared_triggers();
    for (i, why) in [(SETUP, "it brings somebody in"), (ASKS_WHO, "it only asks who came"), (LINKED, "its linked reference is nobody's"), (TELLS_QUIET, "the one it tells is a setup trigger"), (HOLDS_QUIET, "the one it holds is nobody's")] {
        assert!(found.contains(&FormId(R + i)), "{why}: {found:?}");
        assert!(g.trigger_admits(FormId(R + i), guest, false), "{why}");
        assert!(!g.trigger_admits(FormId(R + i), guest, true), "a trap's volume is the guest's own game's: {why}");
    }
    for (i, why) in [
        (STORY, "it sets a stage"),
        (MOVES_PLAYER, "it moves the player"),
        (CONTROLS, "it takes the player's controls"),
        (ACTS_ON_WHO, "it acts on whoever came"),
        (NAMED, "a quest's script names the one it acts on"),
        (0x20, "a quest's script names its linked reference"),
        (TELLS_STORY, "the one it tells moves the story"),
        (KEEPS_PLAYER, "it keeps the player in a variable"),
        (TALKS, "it starts a talk with the player"),
        (TOLD, "the quest's script names the trigger itself"),
        (COUNTED, "the one it brings in counts its death for the quest"),
        (PLACES, "the one it places does"),
        (PARENT, "the one that comes in with the marker does"),
        (PACKAGE_ENDS, "the one it brings in has a package that ends with a stage"),
        (PLACES_WALKER, "the actor it places has a package that sets a stage"),
        (HOLDS, "it acts on somebody of the quest's through a variable"),
        (HOLDS_ANY, "nothing here says whom its variable holds"),
        (LINKED_ON, "the end of its chain of links is somebody of the quest's"),
        (READ_BY_STORY, "an actor's script that tells the quest reads it"),
        (SHOWS_BOX, "a message box does not reach the guest"),
        (SHOWS_BUTTONS, "nor does a message with buttons"),
        (SHOWS_COUNT, "nor one with a number to fill in"),
        (TELLS_READ, "it sets a variable of the one that script reads"),
    ] {
        assert!(!found.contains(&FormId(R + i)), "{why}: {found:?}");
        assert!(!g.trigger_admits(FormId(R + i), guest, false), "{why}");
        assert!(g.trigger_admits(FormId(R + i), FormId::PLAYER_REF, false), "the host's own player sets off every trigger");
    }
    assert!(!found.contains(&FormId(R + PERK_ON_WHO)), "a perk trigger is each player's own");
}

#[test]
fn editing_a_link_rechecks_the_target_of_a_guest_trigger() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    let t = FormId(R + LINKED);
    assert!(g.trigger_admits(t, guest, false));
    for target in [FormId::PLAYER_REF, FormId(R_STORY_PERSON)] {
        g.jip2.links.insert(t, target);
        g.trigger_links_changed();
        assert!(!g.trigger_admits(t, guest, false));
        assert!(g.trigger_admits(t, FormId::PLAYER_REF, false));
        g.jip2.links.remove(&t);
        g.trigger_links_changed();
        assert!(g.trigger_admits(t, guest, false));
    }
}

#[test]
fn repeating_a_link_keeps_the_trigger_cache_until_a_target_changes() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    let t = FormId(R + LINKED);
    let set = |g: &mut Game, target: &str| {
        let query = format!("Begin Function {{}}\nTestSetupRef.SetLinkedReference {target}\nEnd\n");
        g.run_query(&query, fnv_game::game::RunCtx::default()).unwrap();
    };
    set(&mut g, "TestSpawnRef");
    assert_eq!(g.linked_ref(FormId(R + SETUP)), Some(FormId(R_SPAWN)));
    assert!(g.trigger_admits(t, guest, false));
    // A separate link changed behind the cache's back makes a rebuild observable.
    g.jip2.links.insert(t, FormId(R_STORY_PERSON));
    set(&mut g, "TestSpawnRef");
    assert!(g.trigger_admits(t, guest, false));
    set(&mut g, "TestChainRef");
    assert!(!g.trigger_admits(t, guest, false));
}

/// #6200: the guest comes first. What the trigger brings in is there, once, and the message
/// is on the guest's screen.
#[test]
fn a_guests_step_into_a_setup_trigger_sets_the_world_up() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    assert!(!g.world.is_enabled(FormId(R_SPAWN)).unwrap());
    steps(&mut g, SETUP, event::ON_TRIGGER_ENTER, guest);
    assert_eq!(count(&g, SETUP, "iRuns"), 1.0, "`OnTriggerEnter player` takes the guest's step");
    assert!(g.world.is_enabled(FormId(R_SPAWN)).unwrap());
    assert_eq!(g.take_coop_notices(), vec![CoopNotice::Shown { to: guest, message: FormId(MESSAGE) }]);
    assert!(!g.events.iter().any(|e| matches!(e.kind, EventKind::MessageShown { .. })), "not on the host's screen");
    assert_eq!(g.coop_acting, None, "the run is over");
    steps(&mut g, SETUP, event::ON_TRIGGER_LEAVE, guest);
    assert_eq!(count(&g, SETUP, "iOuts"), 1.0, "and its step out");

    steps(&mut g, LINKED, event::ON_TRIGGER_ENTER, guest);
    assert!(g.world.is_enabled(FormId(R_LINKED)).unwrap());

    // The host's own step is as it was.
    steps(&mut g, SETUP, event::ON_TRIGGER_ENTER, FormId::PLAYER_REF);
    assert_eq!(count(&g, SETUP, "iRuns"), 2.0);
    assert!(g.take_coop_notices().is_empty());
    assert!(g.events.iter().any(|e| matches!(e.kind, EventKind::MessageShown { .. })));
}

#[test]
fn a_story_trigger_waits_for_the_hosts_own_player() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    steps(&mut g, STORY, event::ON_TRIGGER_ENTER, guest);
    assert_eq!(count(&g, STORY, "iRuns"), 0.0);
    steps(&mut g, STORY, event::ON_TRIGGER_ENTER, FormId::PLAYER_REF);
    assert_eq!(count(&g, STORY, "iRuns"), 1.0);
}

/// Whoever walked in is the guest's own actor to the script, in a perk trigger as well: a
/// script that moves whoever walked in must not move the host's player. The script's
/// question whether the player walked in is answered yes.
#[test]
fn what_a_script_does_to_whoever_walked_in_never_reaches_the_host() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    assert_eq!(player_cell(&g), Some(FormId(HOST_CELL)));
    g.set_coop_perks(guest, &[PERK]);
    steps(&mut g, PERK_ON_WHO, event::ON_TRIGGER_ENTER, guest);
    // The guest's run keeps variables of its own; that it ran is in the trace.
    assert!(g.events.iter().any(|e| matches!(&e.kind, EventKind::BlockRun { on: Some(r), .. } if *r == FormId(R + PERK_ON_WHO))), "the guest's step ran it");
    assert_eq!(player_cell(&g), Some(FormId(HOST_CELL)), "the host's player stays where it was");
    // Even where such a trigger's event reaches the script.
    steps(&mut g, ACTS_ON_WHO, event::ON_TRIGGER_ENTER, guest);
    assert_eq!(player_cell(&g), Some(FormId(HOST_CELL)));

    steps(&mut g, ASKS_WHO, event::ON_TRIGGER_ENTER, guest);
    assert_eq!(count(&g, ASKS_WHO, "iRuns"), 1.0, "`IsActionRef player` of a guest who walked in");
    steps(&mut g, ASKS_WHO, event::ON_TRIGGER_ENTER, FormId(R_STORY_PERSON));
    assert_eq!(count(&g, ASKS_WHO, "iRuns"), 1.0, "an NPC is not the player");
}

#[test]
fn the_players_are_one_side_in_a_shared_trigger() {
    let f = fixture();
    let (mut g, guest) = host_game(&f);
    let (t, story, host, npc) = (FormId(R + SETUP), FormId(R + STORY), FormId::PLAYER_REF, FormId(R_STORY_PERSON));
    assert!(g.another_player_in(t, host, &[(t, guest)]), "the host comes to where the guest stands");
    assert!(g.another_player_in(t, guest, &[(t, host)]));
    assert!(!g.another_player_in(t, host, &[(t, host)]), "its own place");
    assert!(!g.another_player_in(t, host, &[(t, npc)]), "an NPC is no player");
    assert!(!g.another_player_in(t, host, &[(story, guest)]), "another trigger");
    assert!(!g.another_player_in(story, host, &[(story, guest)]), "a story trigger is not shared");
    // Alone, nothing is shared.
    g.coop_actors.clear();
    assert!(!g.coop_shared_trigger(t));
    assert!(!g.another_player_in(t, host, &[(t, guest)]));
}
