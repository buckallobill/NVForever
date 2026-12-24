//! A script's own death of the player in co-op (`fnv_game::resurrect`, "A script's own
//! death", #6601), with made-up records only: a quest whose script counts a fuse down while
//! the player is near, kills the player when it runs out, then zeroes its counter and stops
//! its own quest, as a quest that expects a reload does. After a co-op revive or respawn the
//! quest runs again with its state from before the kill, and the script is held for a while,
//! so the fuse that ran out does not kill the revived player again at once; a death no
//! script caused leaves everything as the game has it. Every name here is made up.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{event, InstKey, RunCtx};
use fnv_game::resurrect::SCRIPTED_DEATH_HOLD;
use fnv_game::{Game, GameConfig, GameData};
use fnv_script::vm::Value;
use fnv_script::{FunctionTable, VarType};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const QUEST: FormId = FormId(0x900);
const SCRIPT: FormId = FormId(0x901);
const BEEPS: FormId = FormId(0x801);
const NEAR: FormId = FormId(0x802);
/// The fuse's length, seconds.
const FUSE: f64 = 2.0;

/// The made-up quest script: sets up a counter and a fuse; while the player is near, the fuse
/// counts down and the quest beeps; when it runs out the script kills the player and tears
/// its own state down; away from it the fuse is set again. The kill condition (the fuse at
/// zero) lives in the script's own variables.
const SOURCE: &str = "scn SynthFuseScript\nint left\nfloat fuse\nint done\nint ready\nBegin GameMode\n\
if ready == 0\nset ready to 1\nset left to 3\nset fuse to 2\nendif\n\
if SynthNear == 1 && done == 0\n\
if fuse > 0\nset fuse to fuse - GetSecondsPassed\nset SynthBeeps to SynthBeeps + 1\n\
else\nplayer.KillActor\nset done to 1\nset left to 0\nStopQuest SynthFuseQuest\nendif\n\
elseif SynthNear == 0\nset fuse to 2\nendif\nEnd\n";

struct Env;
impl fnv_script::compile::Env for Env {
    fn form(&self, name: &str) -> Option<fnv_script::compile::FormInfo> {
        let (form, sig) = match name.to_ascii_lowercase().as_str() {
            "synthfusequest" => (QUEST.0, *b"QUST"),
            "synthbeeps" => (BEEPS.0, *b"GLOB"),
            "synthnear" => (NEAR.0, *b"GLOB"),
            _ => return None,
        };
        Some(fnv_script::compile::FormInfo { form, sig })
    }
    fn info(&self, _: u32) -> Option<fnv_script::compile::FormInfo> {
        None
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, _: u32) -> Option<u32> {
        None
    }
    fn script_vars(&self, _: u32) -> Option<Vec<fnv_script::VarDecl>> {
        None
    }
}

fn script_unit(table: &FunctionTable, kind: u16, source: &str) -> Vec<fnv_esm::raw::Subrecord> {
    let c = fnv_script::compile::compile(source, table, &Env, None);
    assert!(c.errors().next().is_none(), "{:?}", c.diags);
    let vars: Vec<_> = c.variables.iter().map(|v| (v.index, v.name.as_str(), u8::from(matches!(v.ty, VarType::Int)))).collect();
    let mut sr = unit(kind, &c.bytes, &vars, &[]);
    sr[0].data[4..8].copy_from_slice(&(c.refs.len() as u32).to_le_bytes());
    for r in &c.refs {
        sr.push(match r {
            fnv_script::unit::RefSlot::Form(f) | fnv_script::unit::RefSlot::Unmapped(f) => sub(b"SCRO", f.to_le_bytes().to_vec()),
            fnv_script::unit::RefSlot::Local(v) => sub(b"SCRV", v.to_le_bytes().to_vec()),
        });
    }
    sr.push(sub(b"SCTX", source.as_bytes().to_vec()));
    sr
}

fn script_record(table: &FunctionTable) -> Vec<u8> {
    let mut sr = vec![sub(b"EDID", z("SynthFuseScript"))];
    sr.extend(script_unit(table, 1, SOURCE));
    record(b"SCPT", 0, SCRIPT.0, &sr)
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let path = root.join("script/functions.json");
    let table = FunctionTable::load(&path).unwrap();
    let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let globals: Vec<u8> = [(BEEPS, "SynthBeeps"), (NEAR, "SynthNear")]
        .into_iter()
        .flat_map(|(id, name)| record(b"GLOB", 0, id.0, &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())]))
        .collect();
    let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player")), sub(b"DATA", [500i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    // Flags 1 (start game enabled), priority 50, quest delay 0.5 s.
    let data8 = [vec![1u8, 50, 0, 0], 0.5f32.to_le_bytes().to_vec()].concat();
    let mut q = vec![sub(b"EDID", z("SynthFuseQuest")), sub(b"SCRI", SCRIPT.0.to_le_bytes().to_vec()), sub(b"DATA", data8)];
    q.push(sub(b"INDX", 10i16.to_le_bytes().to_vec()));
    q.push(sub(b"QSDT", vec![fnv_game::quest::STAGE_FAIL]));
    q.extend(script_unit(&table, 0, "player.KillActor\n"));
    let quest = record(b"QUST", 0, QUEST.0, &q);
    let bytes = [tes4(), top(b"GLOB", &globals), top(b"NPC_", &player), top(b"SCPT", &script_record(&table)), top(b"QUST", &quest)].concat();
    let plugins = vec![Plugin::parse(&bytes, "SyntheticScriptedDeath.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture, coop: bool) -> Game<'_> {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();
    g.set_coop_game(coop);
    g.start_quest(QUEST);
    g
}

fn glob(g: &Game<'_>, id: FormId) -> f32 {
    g.world.global(id).unwrap()
}

fn var(g: &Game<'_>, index: u16) -> f64 {
    let Value::Num(n) = g.var(InstKey::Quest { quest: QUEST }, index) else { panic!("not a number") };
    n
}

/// The script's counter (`left`, its first variable: index 1).
fn left(g: &Game<'_>) -> f64 {
    var(g, 1)
}

/// The script's fuse (`fuse`, its second variable).
fn fuse(g: &Game<'_>) -> f64 {
    var(g, 2)
}

fn play(g: &mut Game<'_>, seconds: f64) {
    let end = g.time + seconds;
    while g.time < end {
        g.frames(1);
    }
}

/// Play near the quest's source until its fuse has run out and it has killed the player.
fn play_to_the_blast(g: &mut Game<'_>) {
    g.world.set_global(NEAR, 1.0).unwrap();
    play(g, 1.0);
    assert!(glob(g, BEEPS) > 0.0, "the quest beeps while the player is near");
    assert_eq!(left(g), 3.0);
    play(g, FUSE + 2.0);
    assert!(g.is_dead(FormId::PLAYER_REF), "the script killed the player");
    assert!(!g.quest_state(QUEST).running, "and stopped its own quest");
    assert_eq!(left(g), 0.0);
}

fn beeps_again(g: &mut Game<'_>) -> bool {
    let before = glob(g, BEEPS);
    play(g, 1.5);
    glob(g, BEEPS) > before
}

/// The engine restores the script as part of the co-op revive.
fn revive(g: &mut Game<'_>) {
    g.resurrect_coop_player();
    assert!(g.quest_state(QUEST).running, "the quest runs again");
    assert_eq!(left(g), 3.0, "its counter is as before the kill");
    assert!(fuse(g) <= 0.0, "and so is its fuse: the kill condition is back with it");
}

#[test]
fn a_player_revived_in_place_is_not_killed_again_at_once_and_the_quest_runs_on() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    // Revived where it fell, still near: the script is held, so the fuse at zero does not kill.
    revive(&mut g);
    play(&mut g, 3.0);
    assert!(!g.is_dead(FormId::PLAYER_REF), "no second death right after the revive");
    // The player walks away while the hold lasts. After it the script runs on and sets its
    // own fuse again, as it does for any player in the clear.
    g.world.set_global(NEAR, 0.0).unwrap();
    play(&mut g, SCRIPTED_DEATH_HOLD);
    assert!(!g.is_dead(FormId::PLAYER_REF));
    assert!(g.scripted_holds.is_empty(), "the hold is over");
    assert_eq!(fuse(&g), FUSE);
    // Near again it beeps again, and it can go off a second time.
    g.world.set_global(NEAR, 1.0).unwrap();
    assert!(beeps_again(&mut g), "the quest beeps again");
    play(&mut g, FUSE + 2.0);
    assert!(g.is_dead(FormId::PLAYER_REF), "the fuse kills again when it runs out again");
}

#[test]
fn a_player_that_stays_where_the_script_kills_dies_again_only_after_the_hold() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);
    play(&mut g, SCRIPTED_DEATH_HOLD - 1.0);
    assert!(!g.is_dead(FormId::PLAYER_REF), "held for the whole time");
    play(&mut g, 3.0);
    assert!(g.is_dead(FormId::PLAYER_REF), "the condition still holds: the script kills, as after a reload");
    // And that death can be come back from the same way.
    assert!(g.restore_scripted_death());
}

#[test]
fn without_the_hold_the_state_given_back_kills_in_the_scripts_next_run() {
    // Why the hold is there: the state before the kill is the state that decided to kill.
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);
    g.scripted_holds.clear();
    play(&mut g, 1.5);
    assert!(g.is_dead(FormId::PLAYER_REF), "a death loop");
}

/// Waiting past the hold never revives the player or applies the saved quest and variables.
#[test]
fn without_a_revive_the_player_stays_dead_and_the_quest_stays_stopped() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    let end = g.time + 3.0 * SCRIPTED_DEATH_HOLD;
    while g.time < end {
        g.frames(1);
        assert!(g.is_dead(FormId::PLAYER_REF));
        assert!(!g.quest_state(QUEST).running);
        assert_eq!(left(&g), 0.0);
        assert!(g.scripted_death.is_some());
        assert!(g.scripted_holds.is_empty());
    }
}

/// A failure stage kills once. Reviving restores the quest with the stage already done,
/// so its result never kills again even though there is no script instance to hold.
#[test]
fn a_failure_stage_kills_once_and_stays_done_after_revive() {
    let f = fixture();
    let mut g = game(&f, true);
    assert!(g.set_stage(QUEST, 10));
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(g.scripted_death.as_ref().unwrap().instance.is_none());
    let end = g.time + SCRIPTED_DEATH_HOLD;
    while g.time < end {
        g.frames(1);
        assert!(g.is_dead(FormId::PLAYER_REF));
        assert!(g.quest_state(QUEST).failed);
    }

    g.resurrect_coop_player();
    assert!(!g.is_dead(FormId::PLAYER_REF));
    assert!(!g.quest_state(QUEST).failed);
    assert!(g.quest_state(QUEST).stages_done.contains(&10));
    assert!(g.scripted_death.is_none());
    assert!(g.scripted_holds.is_empty());
    let mut deaths = 0;
    let mut was_dead = false;
    let end = g.time + 30.0;
    while g.time < end {
        g.frames(1);
        let dead = g.is_dead(FormId::PLAYER_REF);
        if dead && !was_dead {
            deaths += 1;
        }
        was_dead = dead;
    }
    assert_eq!(deaths, 0, "the stage result killed the revived player again");
}

/// Only the killing script is held. An ordinary death and revive during that hold
/// cannot replay the consumed record and restart a quest stopped since the first revive.
#[test]
fn the_hold_stops_only_the_script_that_killed() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);
    assert!(g.scripted_holds.contains_key(&InstKey::Quest { quest: QUEST }));
    assert!(g.scripted_death.is_none());
    g.stop_quest(QUEST);
    assert!(!g.quest_state(QUEST).running);
    g.kill(FormId::PLAYER_REF, None);
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(g.scripted_death.is_none());
    g.resurrect_coop_player();
    assert!(!g.is_dead(FormId::PLAYER_REF));
    assert!(!g.quest_state(QUEST).running);
    assert!(g.scripted_death.is_none());
}

#[test]
fn a_respawn_does_the_same_and_it_is_given_back_once() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);
    // Nothing is kept for a second return.
    assert!(!g.restore_scripted_death());
    assert!(g.scripted_death.is_none());
}

#[test]
fn resurrect_actor_does_not_restore_the_killing_script() {
    let f = fixture();
    for animate in [false, true] {
        let mut g = game(&f, true);
        play_to_the_blast(&mut g);
        g.resurrect_actor(FormId::PLAYER_REF, animate);
        assert!(!g.is_dead(FormId::PLAYER_REF));
        assert!(!g.quest_state(QUEST).running);
        assert!(g.scripted_death.is_none(), "a stale record is not kept for a later death");
        assert!(g.scripted_holds.is_empty());
    }
}

/// In single player neither form of ResurrectActor nor an engine revive rewinds the script.
#[test]
fn single_player_keeps_nothing() {
    let f = fixture();
    for animate in [Some(false), Some(true), None] {
        let mut g = game(&f, false);
        play_to_the_blast(&mut g);
        assert!(g.scripted_death.is_none());
        assert!(g.scripted_holds.is_empty());
        match animate {
            Some(animate) => g.resurrect_actor(FormId::PLAYER_REF, animate),
            None => g.resurrect_coop_player(),
        }
        assert!(!g.is_dead(FormId::PLAYER_REF));
        assert!(!g.quest_state(QUEST).running);
        assert_eq!(left(&g), 0.0);
        assert!(g.scripted_death.is_none());
        assert!(!g.restore_scripted_death());
        assert!(g.scripted_holds.is_empty());
    }
}

#[test]
fn a_death_no_script_caused_restores_nothing() {
    let f = fixture();
    let mut g = game(&f, true);
    play(&mut g, 1.5);
    assert_eq!(left(&g), 3.0);
    g.kill(FormId::PLAYER_REF, None);
    assert!(g.scripted_death.is_none());
    assert!(!g.restore_scripted_death());
    assert!(g.scripted_holds.is_empty());
}

#[test]
fn a_recursive_predeath_kill_keeps_the_outer_scripts_state() {
    let f = fixture();
    let mut g = game(&f, true);
    g.run_source(
        r#"SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
            player.KillActor
            SetFunctionValue 0
        End)"#,
        Default::default(),
    ).unwrap();
    play_to_the_blast(&mut g);
    revive(&mut g);
}

#[test]
fn an_engine_raise_outside_the_coop_revive_path_discards_the_snapshot() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);

    // SetUnconscious on a corpse and other engine raises use this path.
    g.resurrect(FormId::PLAYER_REF, false);
    assert!(!g.is_dead(FormId::PLAYER_REF));
    assert!(!g.quest_state(QUEST).running);
    assert_eq!(left(&g), 0.0);
    assert!(g.scripted_death.is_none());
}

#[test]
fn leaving_a_lobby_discards_the_pending_death_before_joining_another() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    g.set_coop_game(false);
    g.set_coop_game(true);
    g.resurrect_coop_player();
    assert!(!g.quest_state(QUEST).running);
    assert_eq!(left(&g), 0.0);
}

#[test]
fn leaving_a_lobby_releases_the_hold_before_returning_to_solo_play() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);

    g.set_coop_game(false);
    play(&mut g, 1.5);
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(g.scripted_death.is_none());
}

#[test]
fn the_restored_instance_clock_restarts_at_the_revive() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    play(&mut g, 20.0);
    revive(&mut g);

    let inst = &g.instances[&InstKey::Quest { quest: QUEST }];
    assert_eq!(inst.run_last, Some(g.time));
    assert_eq!(inst.run_prev, None);
}

#[test]
fn fractional_game_time_keeps_the_full_hold() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    g.time = 6.1;
    revive(&mut g);

    let key = InstKey::Quest { quest: QUEST };
    let context = RunCtx { quest: Some(QUEST), ..Default::default() };
    let deadline = g.time + SCRIPTED_DEATH_HOLD;
    g.time = f64::from_bits(deadline.to_bits() - 1);
    assert!(!g.run_event(key, SCRIPT, event::GAME_MODE, None, context));
    assert!(!g.is_dead(FormId::PLAYER_REF));
    g.time = deadline;
    assert!(g.run_event(key, SCRIPT, event::GAME_MODE, None, context));
    assert!(g.is_dead(FormId::PLAYER_REF));
}

#[test]
fn starting_a_new_game_clears_the_scripted_death_state() {
    let f = fixture();
    for revived in [false, true] {
        let mut g = game(&f, true);
        play_to_the_blast(&mut g);
        if revived {
            revive(&mut g);
        }
        g.new_game();
        assert!(g.scripted_death.is_none());
        assert!(g.scripted_holds.is_empty());
    }
}

#[test]
fn reviving_a_second_death_keeps_the_first_scripts_hold() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);

    let reference = FormId::PLAYER_REF;
    let key = InstKey::Ref { reference };
    let context = RunCtx { self_ref: Some(reference), ..Default::default() };
    // Run another instance of the synthetic script against the same player.
    assert!(g.run_event(key, SCRIPT, event::GAME_MODE, None, context));
    g.instances.get_mut(&key).unwrap().vars.insert(2, Value::Num(0.0));
    assert!(g.run_event(key, SCRIPT, event::GAME_MODE, None, context));
    assert!(g.is_dead(FormId::PLAYER_REF));
    g.resurrect_coop_player();

    assert!(g.start_quest(QUEST));
    let key = InstKey::Quest { quest: QUEST };
    let context = RunCtx { quest: Some(QUEST), ..Default::default() };
    assert!(!g.run_event(key, SCRIPT, event::GAME_MODE, None, context));
    assert!(!g.is_dead(FormId::PLAYER_REF));
}
