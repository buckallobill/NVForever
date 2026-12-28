//! Scripts on placed references that run every frame, on a synthetic plugin built in
//! memory (no game data); the scripts are compiled by NVForever's compiler.
//!
//! - #10223: a script that calls `SetUnconscious 0` every frame leaves its actor dead.
//! - #10226: a reference's first frame after its cell loads again does not count the time
//!   it was away in GetSecondsPassed.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, InstKey};
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarDecl};
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const ROOM: FormId = FormId(0x200);
const ELSEWHERE: FormId = FormId(0x201);
const ROBOT: u32 = 0x800;
const ROBOT_REF: FormId = FormId(0x300);
const ROBOT_SCRIPT: u32 = 0x810;
const TIMER: u32 = 0x801;
const TIMER_REF: FormId = FormId(0x301);
const TIMER_SCRIPT: u32 = 0x811;
const STOPWATCH: u32 = 0x802;
const STOPWATCH_REF: FormId = FormId(0x302);
const STOPWATCH_SCRIPT: u32 = 0x812;
/// The scripts' variables, the first of each.
const FIRST_VAR: u16 = 1;

/// The robot's script: the command to wake, in every frame.
const KEEP_AWAKE: &str = "scn KeepAwakeScript
Begin GameMode
  SetUnconscious 0
End
";

/// A scene's timer, set to 0 as the cell loads.
const SCENE_TIMER: &str = "scn SceneTimerScript
float fTimer
Begin OnLoad
  set fTimer to 0
End
Begin GameMode
  set fTimer to fTimer + GetSecondsPassed
End
";

/// A timer nothing sets back.
const RUNNING_TIMER: &str = "scn RunningTimerScript
float fTimer
Begin GameMode
  set fTimer to fTimer + GetSecondsPassed
End
";

/// No script here names a form but its own reference.
struct Names;

impl Env for Names {
    fn form(&self, _: &str) -> Option<FormInfo> {
        None
    }
    fn info(&self, _: u32) -> Option<FormInfo> {
        None
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, form: u32) -> Option<u32> {
        Some(form)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

fn scpt(table: &FunctionTable, id: u32, edid: &str, source: &str, vars: &[(u32, &str, u8)]) -> Vec<u8> {
    let c = compile(source, table, &Names, None);
    assert!(c.errors().next().is_none(), "{:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    record(b"SCPT", 0, id, &[vec![sub(b"EDID", z(edid))], unit(0, &c.bytes, vars, &refs)].concat())
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    let mut acbs = vec![0u8; 24];
    acbs[4..6].copy_from_slice(&50u16.to_le_bytes());
    let robot = record(
        b"NPC_",
        0,
        ROBOT,
        &[sub(b"EDID", z("TestRobot")), sub(b"ACBS", acbs), sub(b"SCRI", u32s(&[ROBOT_SCRIPT])), sub(b"DATA", [30i32.to_le_bytes().to_vec(), vec![5; 7]].concat())],
    );
    let acti = |id: u32, edid: &str, script: u32| record(b"ACTI", 0, id, &[sub(b"EDID", z(edid)), sub(b"SCRI", u32s(&[script]))]);
    let placed = |sig: &[u8; 4], id: FormId, edid: &str, base: u32| record(sig, 0, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])]);
    let refs = [
        placed(b"ACHR", ROBOT_REF, "TestRobotREF", ROBOT),
        placed(b"REFR", TIMER_REF, "TestTimerREF", TIMER),
        placed(b"REFR", STOPWATCH_REF, "TestStopwatchREF", STOPWATCH),
    ]
    .concat();
    let timer = [(u32::from(FIRST_VAR), "fTimer", 0)];
    let scripts = [
        scpt(table, ROBOT_SCRIPT, "KeepAwakeScript", KEEP_AWAKE, &[]),
        scpt(table, TIMER_SCRIPT, "SceneTimerScript", SCENE_TIMER, &timer),
        scpt(table, STOPWATCH_SCRIPT, "RunningTimerScript", RUNNING_TIMER, &timer),
    ]
    .concat();
    let cell = |id: FormId, edid: &str, refs: &[u8]| {
        [record(b"CELL", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![1])]), group(id.0.to_le_bytes(), 6, &group(id.0.to_le_bytes(), 8, refs))].concat()
    };
    let cells = [cell(ROOM, "TestRoom", &refs), cell(ELSEWHERE, "TestElsewhere", &[])].concat();
    [
        tes4(),
        top(b"SCPT", &scripts),
        top(b"ACTI", &[acti(TIMER, "TestTimer", TIMER_SCRIPT), acti(STOPWATCH, "TestStopwatch", STOPWATCH_SCRIPT)].concat()),
        top(b"NPC_", &robot),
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
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let functions = schemas.join("script/functions.json");
    let table = FunctionTable::load(&functions).unwrap();
    let plugins = [Plugin::parse(&plugin(&table), "ReferenceScripts.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
    g.set_loaded([ROOM].into());
    g
}

fn unconscious(g: &Game) -> bool {
    g.extra.get(&ROBOT_REF).is_some_and(|e| e.unconscious)
}

/// #10223: robots whose script wakes them in every frame could not be killed, as
/// `SetUnconscious` brought a dead actor back whatever its flag was. With 1 it still does.
#[test]
fn a_script_that_wakes_its_actor_every_frame_leaves_it_dead() {
    let f = fixture();
    let mut g = game(&f);
    let run = |g: &mut Game, line: &str| g.run_source(line, Default::default()).unwrap();
    // The script does run: it wakes an unconscious robot.
    run(&mut g, "TestRobotREF.SetUnconscious 1");
    assert!(unconscious(&g));
    g.tick();
    g.tick();
    assert!(!unconscious(&g), "woken by its script");
    run(&mut g, "TestRobotREF.KillActor");
    for frame in 0..120 {
        g.tick();
        assert!(g.is_dead(ROBOT_REF), "alive again in frame {frame}");
    }
    // Dead while it was unconscious: waking it does not bring it back either.
    g.resurrect(ROBOT_REF, false);
    run(&mut g, "TestRobotREF.SetUnconscious 1\nTestRobotREF.KillActor");
    g.tick();
    g.tick();
    assert!(g.is_dead(ROBOT_REF));
    assert!(!unconscious(&g));
    // Flag 1 on the dead: back, and unconscious (observed), until its script wakes it.
    run(&mut g, "TestRobotREF.SetUnconscious 1");
    assert!(!g.is_dead(ROBOT_REF) && unconscious(&g));
    g.tick();
    g.tick();
    assert!(!g.is_dead(ROBOT_REF) && !unconscious(&g));
}

/// #10226: the penthouse scene's timer, set to 0 in OnLoad, took all the time since the
/// player's last visit in its first frame, so every step of the scene came at once. A
/// timer nothing sets back does not count the time away either, as nothing ran there; nor
/// does the scene's on a return to a cell still in memory, where OnLoad does not run (#10169).
#[test]
fn the_first_frame_after_a_cell_loads_again_does_not_count_the_time_away() {
    let f = fixture();
    let mut g = game(&f);
    let seconds = |g: &Game, r: FormId| match g.var(InstKey::Ref { reference: r }, FIRST_VAR) {
        Value::Num(x) => x,
        v => panic!("{v:?}"),
    };
    let run = |g: &mut Game, frames: usize| (0..frames).for_each(|_| g.tick());
    run(&mut g, 121);
    let (first, before) = (seconds(&g, TIMER_REF), seconds(&g, STOPWATCH_REF));
    let frame = g.cfg.frame_seconds;
    assert!((first - 120.0 * frame).abs() < 0.5 * frame && (before - first).abs() < 1e-9, "the first visit: {first} and {before} s");
    for (visit, read_again) in [(2, true), (3, false), (4, true)] {
        let before = seconds(&g, STOPWATCH_REF);
        let left_at = if read_again { 0.0 } else { seconds(&g, TIMER_REF) };
        g.set_loaded([ELSEWHERE].into());
        if read_again {
            g.run_source("PurgeCellBuffers", Default::default()).unwrap();
        }
        run(&mut g, 3000);
        assert_eq!(seconds(&g, STOPWATCH_REF), before, "it does not run while away");
        g.set_loaded([ROOM].into());
        g.tick();
        let (scene, running) = (seconds(&g, TIMER_REF) - left_at, seconds(&g, STOPWATCH_REF) - before);
        assert!((0.0..=2.0 * frame).contains(&scene), "visit {visit}: the scene's timer is at {scene} s in its first frame");
        assert!((0.0..=2.0 * frame).contains(&running), "visit {visit}: {running} s counted for the time away");
        run(&mut g, 120);
        let scene = seconds(&g, TIMER_REF) - left_at;
        assert!((scene - 120.0 * frame).abs() <= 2.0 * frame, "visit {visit}: {scene} s after 120 frames");
    }
}
