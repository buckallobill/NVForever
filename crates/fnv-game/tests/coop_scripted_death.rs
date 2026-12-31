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
const TOKEN: FormId = FormId(0x903);
/// The fuse's length, seconds.
const FUSE: f64 = 2.0;

/// The made-up quest script: sets up a counter and a fuse; away from the danger the fuse is
/// set anew; near it every run of the script (each half second, the quest's delay) beeps and
/// takes half a second off the fuse; when none is left the script kills the player and then
/// tears its own state down. The kill condition (the fuse at zero) lives in the script's own
/// variables.
const SOURCE: &str = "scn SynthFuseScript\nint left\nfloat fuse\nint done\nint ready\nBegin GameMode\n\
if ready == 0\nset ready to 1\nset left to 3\nset fuse to 2\nendif\n\
if SynthNear == 0\nset fuse to 2\n\
elseif fuse > 0\nset SynthBeeps to SynthBeeps + 1\nset fuse to fuse - 0.5\n\
elseif done == 0\nplayer.KillActor\nset left to 0\nStopQuest SynthFuseQuest\nset done to 1\nendif\nEnd\n";

struct Env;
impl fnv_script::compile::Env for Env {
    fn form(&self, name: &str) -> Option<fnv_script::compile::FormInfo> {
        let (form, sig) = match name.to_ascii_lowercase().as_str() {
            "synthfusequest" => (QUEST.0, *b"QUST"),
            "synthbeeps" => (BEEPS.0, *b"GLOB"),
            "synthnear" => (NEAR.0, *b"GLOB"),
            "synthpay" => (fnv_game::coop_rewards::CAPS.0, *b"MISC"),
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
    fn script_vars(&self, form: u32) -> Option<Vec<fnv_script::VarDecl>> {
        (form == QUEST.0).then(|| vec![fnv_script::VarDecl { index: 1, name: "left".into(), ty: VarType::Int }])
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

fn script_record(table: &FunctionTable, source: &str) -> Vec<u8> {
    let mut sr = vec![sub(b"EDID", z("SynthFuseScript"))];
    sr.extend(script_unit(table, 1, source));
    record(b"SCPT", 0, SCRIPT.0, &sr)
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    fixture_of(SOURCE)
}

/// The fixture with `source` as the quest's script.
fn fixture_of(source: &str) -> Fixture {
    fixture_with_result(source, "player.KillActor\n")
}

fn fixture_with_result(source: &str, result: &str) -> Fixture {
    fixture_with_extra(source, result, |_, _| Vec::new())
}

fn fixture_with_extra(source: &str, result: &str, extra: impl FnOnce(&FunctionTable, &mut Vec<fnv_esm::raw::Subrecord>) -> Vec<u8>) -> Fixture {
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
    q.extend(script_unit(&table, 0, result));
    q.push(sub(b"QSDT", vec![0]));
    q.extend(script_unit(&table, 0, "set SynthBeeps to SynthBeeps + 1\n"));
    for stage in [20i16, 30, 40] {
        q.push(sub(b"INDX", stage.to_le_bytes().to_vec()));
        q.push(sub(b"QSDT", vec![0]));
    }
    let extra = extra(&table, &mut q);
    for objective in [1i32, 2] {
        q.push(sub(b"QOBJ", objective.to_le_bytes().to_vec()));
        q.push(sub(b"NNAM", z("Made up")));
    }
    let quest = record(b"QUST", 0, QUEST.0, &q);
    let token = record(b"MISC", 0, TOKEN.0, &[sub(b"EDID", z("SynthToken")), sub(b"DATA", vec![0; 8])]);
    let bytes = [tes4(), top(b"GLOB", &globals), top(b"MISC", &token), top(b"NPC_", &player), top(b"SCPT", &script_record(&table, source)), top(b"QUST", &quest), extra].concat();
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

#[test]
fn a_callers_next_stage_survives_the_killing_result() {
    let f = fixture();
    let mut g = game(&f, true);
    g.run_source("SetStage SynthFuseQuest 10\nSetStage SynthFuseQuest 20", Default::default()).unwrap();
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(g.quest_state(QUEST).failed);
    assert!(g.quest_state(QUEST).stages_done.contains(&20));
    g.resurrect_coop_player();
    let q = g.quest_state(QUEST);
    assert!(!q.failed);
    assert!(q.stages_done.contains(&10));
    assert!(q.stages_done.contains(&20));
    assert!(!g.set_stage(QUEST, 20));
}

#[test]
fn a_later_terminal_stage_keeps_its_outcome_after_a_killing_failure() {
    for flag in [fnv_game::quest::STAGE_COMPLETE, fnv_game::quest::STAGE_FAIL] {
        let mut f = fixture();
        f.data.quests.get_mut(&QUEST).unwrap().stages.get_mut(&20).unwrap()[0].flags = flag;
        let mut g = game(&f, true);
        assert!(g.set_stage(QUEST, 10));
        assert!(g.is_dead(FormId::PLAYER_REF) && g.quest_state(QUEST).failed);
        assert!(g.set_stage(QUEST, 20));
        g.resurrect_coop_player();
        let q = g.quest_state(QUEST);
        assert!(q.completed && q.stages_done.contains(&20));
        assert_eq!(q.failed, flag == fnv_game::quest::STAGE_FAIL);
        assert!(!g.set_stage(QUEST, 20));
    }
}

#[test]
fn only_a_lasting_success_protects_against_a_later_failure_stage() {
    use fnv_game::quest::{STAGE_COMPLETE, STAGE_FAIL};
    use fnv_game::trace::EventKind;
    let mut f = fixture();
    let stages = &mut f.data.quests.get_mut(&QUEST).unwrap().stages;
    stages.get_mut(&10).unwrap()[0].flags = STAGE_COMPLETE;
    stages.get_mut(&20).unwrap()[0].flags = STAGE_FAIL;
    for already_complete in [false, true] {
        let mut g = game(&f, true);
        if already_complete {
            g.run_source("CompleteQuest SynthFuseQuest", Default::default()).unwrap();
        }
        g.coop_rewards.on = true;
        assert!(g.set_stage(QUEST, 10));
        assert!(g.is_dead(FormId::PLAYER_REF) && g.quest_state(QUEST).completed);
        assert!(g.coop_rewards.ended.is_empty());
        assert!(g.set_stage(QUEST, 20));
        g.resurrect_coop_player();
        let q = g.quest_state(QUEST);
        assert!(q.completed && q.stages_done.contains(&20));
        assert_eq!(q.stage(), 20);
        assert_eq!(q.failed, !already_complete);
        assert!(!g.set_stage(QUEST, 20));
        let failures = g.events.iter().filter(|e| matches!(e.kind, EventKind::QuestFailed { quest: QUEST, .. })).count();
        assert_eq!(failures, usize::from(!already_complete));
        if already_complete {
            assert!(g.coop_rewards.ended.is_empty());
        } else {
            assert_eq!(g.coop_rewards.ended, [(QUEST, true)]);
        }
    }
}

#[test]
fn only_the_killing_entry_of_a_repeatable_stage_is_held() {
    for repeat in [false, true] {
        let mut f = fixture();
        if repeat {
            f.data.quests.get_mut(&QUEST).unwrap().flags |= fnv_game::quest::ALLOW_REPEATED_STAGES;
        }
        let mut g = game(&f, true);
        assert!(g.set_stage(QUEST, 10));
        assert!(g.is_dead(FormId::PLAYER_REF));
        assert_eq!(glob(&g, BEEPS), 1.0);
        g.resurrect_coop_player();
        assert_eq!(g.set_stage(QUEST, 10), repeat);
        assert!(!g.is_dead(FormId::PLAYER_REF));
        assert!(!g.quest_state(QUEST).failed);
        assert_eq!(glob(&g, BEEPS), if repeat { 2.0 } else { 1.0 });
        g.time += SCRIPTED_DEATH_HOLD;
        assert_eq!(g.set_stage(QUEST, 10), repeat);
        assert_eq!(g.is_dead(FormId::PLAYER_REF), repeat);
    }
}

#[test]
fn a_later_reset_retires_the_killing_stage_result() {
    for repeat in [false, true] {
        let mut f = fixture_with_result(SOURCE, "if SynthNear == 1\nplayer.KillActor\nStopQuest SynthFuseQuest\nendif\n");
        // Off by default, so the reset and the killing result both leave it stopped.
        f.data.quests.get_mut(&QUEST).unwrap().flags = if repeat { fnv_game::quest::ALLOW_REPEATED_STAGES } else { 0 };
        let mut g = game(&f, true);
        g.world.set_global(NEAR, 1.0).unwrap();
        assert!(g.set_stage(QUEST, 20));
        assert!(g.set_stage(QUEST, 10));
        assert!(g.is_dead(FormId::PLAYER_REF));
        assert!(!g.quest_state(QUEST).running);
        g.run_source("ResetQuest SynthFuseQuest", Default::default()).unwrap();
        g.resurrect_coop_player();
        assert!(!g.is_dead(FormId::PLAYER_REF));
        let q = g.quest_state(QUEST);
        assert!(!q.running, "revive restarted the reset quest");
        assert!(!q.completed && !q.failed);
        assert!(q.stages_done.is_empty());
        assert_eq!(q.stage(), 0);

        // Only a repeat consults the hold. Record the stage safely first.
        g.world.set_global(NEAR, 0.0).unwrap();
        assert!(g.set_stage(QUEST, 10));
        assert!(!g.is_dead(FormId::PLAYER_REF));
        assert!(g.quest_state(QUEST).stages_done.contains(&10));
        g.world.set_global(NEAR, 1.0).unwrap();
        assert_eq!(g.set_stage(QUEST, 10), repeat);
        assert_eq!(g.is_dead(FormId::PLAYER_REF), repeat);
    }
}

#[test]
fn resetting_after_revive_releases_the_old_stage_entry() {
    let mut f = fixture_with_result(SOURCE, "if SynthNear == 1\nplayer.KillActor\nendif\n");
    f.data.quests.get_mut(&QUEST).unwrap().flags |= fnv_game::quest::ALLOW_REPEATED_STAGES;
    let mut g = game(&f, true);
    g.world.set_global(NEAR, 1.0).unwrap();
    assert!(g.set_stage(QUEST, 10));
    assert!(g.is_dead(FormId::PLAYER_REF));
    g.resurrect_coop_player();
    g.run_source("ResetQuest SynthFuseQuest", Default::default()).unwrap();
    // The first request is safe. Only the repeat would consult a stale hold.
    g.world.set_global(NEAR, 0.0).unwrap();
    assert!(g.set_stage(QUEST, 10));
    assert!(!g.is_dead(FormId::PLAYER_REF));
    g.world.set_global(NEAR, 1.0).unwrap();
    assert!(g.set_stage(QUEST, 10));
    assert!(g.is_dead(FormId::PLAYER_REF));
}

#[test]
fn a_reset_inside_the_killing_stage_is_undone_on_revive() {
    let mut f = fixture_with_result(SOURCE, "player.KillActor\nStopQuest SynthFuseQuest\nResetQuest SynthFuseQuest\n");
    f.data.quests.get_mut(&QUEST).unwrap().flags = fnv_game::quest::ALLOW_REPEATED_STAGES;
    let mut g = game(&f, true);
    assert!(g.set_stage(QUEST, 20));
    assert!(g.set_stage(QUEST, 10));
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(!g.quest_state(QUEST).running);
    assert!(g.quest_state(QUEST).stages_done.is_empty());

    g.resurrect_coop_player();
    let q = g.quest_state(QUEST);
    assert!(q.running && !q.completed && !q.failed);
    assert_eq!(q.stages_done.into_iter().collect::<Vec<_>>(), [10, 20]);
    assert!(g.set_stage(QUEST, 10));
    assert!(!g.is_dead(FormId::PLAYER_REF));
    assert!(!g.quest_state(QUEST).failed);
    assert_eq!(glob(&g, BEEPS), 2.0);
}

#[test]
fn a_guests_repeatable_stage_hold_ends_on_load_or_leaving_the_lobby() {
    let mut f = fixture();
    f.data.quests.get_mut(&QUEST).unwrap().flags |= fnv_game::quest::ALLOW_REPEATED_STAGES;
    let mut g = game(&f, true);
    g.coop_guest = true;
    assert!(g.set_stage(QUEST, 10));
    g.resurrect_coop_player();
    assert!(g.set_stage(QUEST, 10));
    assert!(!g.is_dead(FormId::PLAYER_REF));

    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut loaded = fnv_extender::restore(&f.data, world, GameConfig::default(), &g.snapshot()).unwrap();
    loaded.set_coop_game(true);
    assert!(loaded.set_stage(QUEST, 10));
    assert!(loaded.is_dead(FormId::PLAYER_REF));
    g.set_coop_game(false);
    assert!(g.set_stage(QUEST, 10));
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(g.scripted_death.is_none());
}

#[test]
fn a_finished_effect_stays_gone_after_revive() {
    let f = fixture_of("scn SynthFuseScript\nint left\nBegin ScriptEffectFinish\nset left to 3\nplayer.KillActor\nEnd\n");
    let mut g = game(&f, true);
    let id = g.next_effect;
    g.next_effect += 1;
    let key = InstKey::Effect { id };
    g.effects.push(fnv_game::game::ActiveEffect {
        id, target: FormId(0x902), source: FormId(0x903), effect: FormId(0x904), index: 0,
        magnitude: 1, duration: 1.0, elapsed: 1.0, permanent: false, caster: None,
        script: Some(SCRIPT), change: None, usage: 0.0, worn: None, inactive: false, scripted: false, flags: 0, aid_state: Default::default(),
    });
    g.finish_effect(id, true);
    assert!(g.is_dead(FormId::PLAYER_REF));
    assert!(g.scripted_death.as_ref().unwrap().instance.is_some());
    assert!(!g.instances.contains_key(&key));
    g.resurrect_coop_player();
    assert!(!g.instances.contains_key(&key));
    assert!(!g.scripted_holds.contains_key(&key));
    assert!(!g.snapshot().instances.iter().any(|(k, _)| *k == key));
}

#[test]
fn a_replacement_script_keeps_its_locals_but_the_quest_is_restored() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    let key = InstKey::Quest { quest: QUEST };
    let inst = g.instances.get_mut(&key).unwrap();
    inst.script = Some(FormId(0x905));
    inst.vars.insert(1, Value::Num(8.0));
    inst.run_last = Some(1.0);
    g.resurrect_coop_player();
    assert!(g.quest_state(QUEST).running);
    assert_eq!(g.instances[&key].run_last, Some(1.0));
    assert_eq!(left(&g), 8.0);
    assert_eq!(var(&g, 3), 1.0);
    assert!(!g.scripted_holds.contains_key(&key));
}

#[test]
fn set_script_on_a_placed_reference_retires_the_killers_locals_clock_and_wait() {
    const CELL: FormId = FormId(0x910);
    const BASE: FormId = FormId(0x911);
    const PLACED: FormId = FormId(0x912);
    const KILLER: FormId = FormId(0x913);
    const REPLACEMENT: FormId = FormId(0x914);
    let f = fixture_with_extra(SOURCE, "player.KillActor\n", |table, _| {
        let object_script = |id: FormId, name: &str, body: &str| {
            let mut sr = vec![sub(b"EDID", z(name))];
            sr.extend(script_unit(table, 0, &format!("scn {name}\nint left\nBegin GameMode\n{body}\nEnd\n")));
            record(b"SCPT", 0, id.0, &sr)
        };
        let a = object_script(KILLER, "SynthKiller", "set left to 3\nplayer.KillActor\nset left to 0\nScriptWait 5\nset left to 4");
        let b = object_script(REPLACEMENT, "SynthReplacement", "set left to 8");
        let base = record(b"ACTI", 0, BASE.0, &[sub(b"EDID", z("SynthSwitch")), sub(b"SCRI", KILLER.0.to_le_bytes().to_vec())]);
        let placed = record(b"REFR", 0, PLACED.0, &[sub(b"NAME", BASE.0.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
        let cell = record(b"CELL", 0, CELL.0, &[sub(b"EDID", z("SynthRoom")), sub(b"DATA", vec![1])]);
        let children = group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &placed));
        [top(b"SCPT", &[a, b].concat()), top(b"ACTI", &base), top(b"CELL", &[cell, children].concat())].concat()
    });
    let key = InstKey::Ref { reference: PLACED };
    for run_replacement in [true, false] {
        let mut g = game(&f, true);
        g.set_loaded([CELL].into_iter().collect());
        g.tick();
        assert!(g.is_dead(FormId::PLAYER_REF));
        assert_eq!(g.jip.waits[&key].script, KILLER);
        assert_eq!(g.var(key, 1), Value::ZERO);
        g.run_source("SetScript SynthReplacement SynthSwitch", Default::default()).unwrap();
        assert_eq!(g.ref_script(PLACED), Some(REPLACEMENT));
        if run_replacement {
            g.tick();
            assert_eq!(g.var(key, 1), Value::Num(8.0));
            assert!(g.instances[&key].run_prev.is_some());
            assert!(!g.jip.waits.contains_key(&key));
        }
        let instance = g.instances[&key].clone();
        g.time += 1.0;
        g.resurrect_coop_player();
        assert_eq!(g.instances[&key], instance, "revive must preserve the locals and clock");
        assert!(!g.jip.waits.contains_key(&key));
        assert!(!g.scripted_holds.contains_key(&key));
    }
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
fn a_reset_retires_the_killing_instance_even_with_the_same_script() {
    let f = fixture();
    let key = InstKey::Quest { quest: QUEST };
    for after_revive in [false, true] {
        let mut g = game(&f, true);
        play_to_the_blast(&mut g);
        if after_revive {
            revive(&mut g);
            assert!(g.scripted_holds.contains_key(&key));
        }
        g.run_source("ResetQuest SynthFuseQuest", Default::default()).unwrap();
        g.store_raw(key, Some(SCRIPT), 2, Value::Num(9.0));
        if !after_revive {
            g.resurrect_coop_player();
        }
        assert_eq!(fuse(&g), 9.0);
        assert!(!g.scripted_holds.contains_key(&key));
        assert!(g.quest_state(QUEST).running);
    }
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
    assert_eq!(g.take_resurrections().len(), 1);
    g.resurrect_coop_player();
    assert!(g.take_resurrections().is_empty(), "a duplicate revive cannot raise a live player");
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

#[test]
fn a_fresh_instance_on_the_same_key_does_not_inherit_the_hold() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    revive(&mut g);
    let key = InstKey::Quest { quest: QUEST };
    g.instances.remove(&key);
    g.world.set_global(NEAR, 0.0).unwrap();
    let ctx = RunCtx { quest: Some(QUEST), ..Default::default() };
    assert!(g.run_event(key, SCRIPT, event::GAME_MODE, None, ctx));
    assert!(!g.scripted_holds.contains_key(&key));
}

/// Play until the script has killed the player.
fn play_until_dead(g: &mut Game<'_>) {
    g.world.set_global(NEAR, 1.0).unwrap();
    for _ in 0..1200 {
        g.frames(1);
        if g.is_dead(FormId::PLAYER_REF) {
            return;
        }
    }
    panic!("the script did not kill the player");
}

#[test]
fn revive_publishes_zero_for_a_quest_local_first_written_after_the_kill() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    let mut heard = g.story_view().vars;
    assert_eq!(heard.get(&(QUEST, 3)), Some(&Value::Num(1.0)));
    revive(&mut g);
    let page = g.story_view().vars;
    heard.extend(page.clone());
    assert_eq!(heard.get(&(QUEST, 3)), Some(&Value::ZERO));
    assert_eq!(heard, page, "an existing guest and a late joiner agree");
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let loaded = fnv_extender::restore(&f.data, world, GameConfig::default(), &g.snapshot()).unwrap();
    assert_eq!(loaded.story_view().vars.get(&(QUEST, 3)), Some(&Value::ZERO));
    assert!(loaded.scripted_holds.is_empty());
}

#[test]
fn a_guest_gets_zero_even_if_the_killing_script_cleared_the_slot_after_a_wait() {
    let f = fixture_of("scn SynthFuseScript\nint left\nBegin GameMode\nif SynthNear == 1\n\
player.KillActor\nset left to 9\nScriptWait 3\nSynthFuseQuest.ResetAllVariables\nset SynthBeeps to 1\nendif\nEnd\n");
    let mut host = game(&f, true);
    let key = InstKey::Quest { quest: QUEST };
    play_until_dead(&mut host);
    assert!(host.jip.waits.contains_key(&key));
    let hear = |guest: &mut Game<'_>, host: &Game<'_>| {
        guest.coop_apply_story_pages([host.story_view().vars], |g, page| g.coop_host_story.vars.extend(page));
    };
    let mut guest = game(&f, true);
    guest.coop_guest = true;
    hear(&mut guest, &host);
    assert_eq!(guest.coop_host_story.vars[&(QUEST, 1)], Value::Num(9.0));

    host.world.set_global(NEAR, 0.0).unwrap();
    play(&mut host, 3.0);
    assert_eq!(glob(&host, BEEPS), 1.0, "the killing block resumed");
    assert!(!host.instances[&key].vars.contains_key(&1));
    host.resurrect_coop_player();
    hear(&mut guest, &host);
    let mut fresh = game(&f, true);
    fresh.coop_guest = true;
    hear(&mut fresh, &host);
    assert_eq!(guest.coop_host_story.vars[&(QUEST, 1)], Value::ZERO);
    assert_eq!(guest.coop_host_story.vars, fresh.coop_host_story.vars);
}

#[test]
fn a_guest_reference_steps_the_saved_counter_independently_of_the_host() {
    let f = fixture_of(&format!("{SOURCE}Begin OnActivate\nset SynthFuseQuest.left to SynthFuseQuest.left - 1\nEnd\n"));
    let mut g = game(&f, true);
    g.coop_guest = true;
    g.coop_host_story.vars.insert((QUEST, 1), Value::Num(5.0));
    play_to_the_blast(&mut g);
    let reference = FormId(0x902);
    let ctx = RunCtx { self_ref: Some(reference), ..Default::default() };
    assert!(g.run_event(InstKey::Ref { reference }, SCRIPT, event::ON_ACTIVATE, None, ctx));
    assert_eq!(left(&g), 4.0, "the live read used the host's five");
    g.resurrect_coop_player();
    assert_eq!(left(&g), 2.0, "the saved three was stepped down once");
    assert_eq!(g.coop_host_story.vars[&(QUEST, 1)], Value::Num(5.0));
}

#[test]
fn a_saved_integer_is_converted_after_the_step() {
    for (start, op, live, restored) in [
        (3, "- 0.5", 0.0, 2.0),
        (i32::MAX, "+ 1", 1.0, f64::from(i32::MIN)),
    ] {
        let f = fixture_of(&SOURCE.replace("set left to 3", &format!("set left to {start}")));
        let mut g = game(&f, true);
        play_until_dead(&mut g);
        assert_eq!(left(&g), 0.0);
        g.run_source(&format!("set SynthFuseQuest.left to SynthFuseQuest.left {op}"), Default::default()).unwrap();
        assert_eq!(left(&g), live);
        g.resurrect_coop_player();
        assert_eq!(left(&g), restored);
    }
}

/// A stage and an objective set by others while the player is down stay; what the killing
/// script did itself (its counter, its stopped quest) is still undone.
#[test]
fn a_stage_set_while_the_player_is_dead_survives_the_revive() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    g.run_source("SetStage SynthFuseQuest 20", Default::default()).unwrap();
    g.run_source("SetObjectiveDisplayed SynthFuseQuest 1 1", Default::default()).unwrap();
    assert!(g.quest_state(QUEST).stages_done.contains(&20));
    revive(&mut g);
    let quest = g.quest_state(QUEST);
    assert!(quest.stages_done.contains(&20), "the stage stays");
    assert!(quest.objectives[&1].displayed, "and so does the objective");
}

/// The killing script zeroes its counter after the kill (3 to 0). A step by another script is
/// counted from the value before the kill; a value it sets stays, the script's own 0 too.
#[test]
fn a_variable_another_script_lowers_while_the_player_is_dead_stays_lowered() {
    let f = fixture();
    for (line, lowered, back) in [
        ("set SynthFuseQuest.left to SynthFuseQuest.left - 1", -1.0, 2.0),
        ("set SynthFuseQuest.left to SynthFuseQuest.left + 1", 1.0, 4.0),
        ("set SynthFuseQuest.left to 1", 1.0, 1.0),
        ("set SynthFuseQuest.left to 0", 0.0, 0.0),
    ] {
        let mut g = game(&f, true);
        play_to_the_blast(&mut g);
        assert_eq!(var(&g, 3), 1.0);
        g.run_source(line, Default::default()).unwrap();
        assert_eq!(left(&g), lowered, "{line}");
        g.resurrect_coop_player();
        assert_eq!(left(&g), back, "{line}");
        assert_eq!(var(&g, 3), 0.0, "the script's own flag is undone");
        assert!(g.quest_state(QUEST).running, "and its stopped quest runs again");
    }
}

/// A script whose work after the kill, in every kind of state it owns, goes on after a
/// ScriptWait.
const WAITING: &str = "scn SynthFuseScript\nint left\nref who\nint done\nBegin GameMode\n\
if SynthNear == 1 && done == 0\nset left to 3\nplayer.KillActor\nset done to 1\nset left to 0\n\
set who to SynthFuseQuest\nSetStage SynthFuseQuest 20\nSetObjectiveDisplayed SynthFuseQuest 1 1\n\
ScriptWait 4\nset left to 7\nSetStage SynthFuseQuest 30\nendif\nEnd\n";

#[test]
fn replacing_a_wait_transfers_ownership_in_both_orders() {
    let f = fixture_of(&format!("{WAITING}Begin OnActivate\nScriptWait 1\nset left to 8\nEnd\n"));
    let key = InstKey::Quest { quest: QUEST };
    let ctx = RunCtx { quest: Some(QUEST), ..Default::default() };
    let activate = |g: &mut Game<'_>| assert!(g.run_event(key, SCRIPT, event::ON_ACTIVATE, None, ctx));
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    activate(&mut g);
    g.resurrect_coop_player();
    assert!(g.jip.waits.contains_key(&key));
    activate(&mut g);
    assert_eq!(left(&g), 8.0);

    let mut g = game(&f, true);
    play_until_dead(&mut g);
    activate(&mut g);
    activate(&mut g);
    g.resurrect_coop_player();
    assert_eq!(left(&g), 8.0, "the event resumed while down and kept its write");

    let mut g = game(&f, true);
    activate(&mut g);
    assert!(g.jip.waits.contains_key(&key));
    play_until_dead(&mut g);
    g.resurrect_coop_player();
    assert!(!g.jip.waits.contains_key(&key));
    g.world.set_global(NEAR, 0.0).unwrap();
    play(&mut g, SCRIPTED_DEATH_HOLD + 4.0);
    assert_eq!(left(&g), 3.0);
}

#[test]
fn a_revive_during_the_scripts_wait_undoes_its_work_and_drops_the_rest() {
    let f = fixture_of(WAITING);
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    let key = InstKey::Quest { quest: QUEST };
    assert_eq!(left(&g), 0.0);
    assert_eq!(g.var(key, 2), Value::Ref(QUEST.0));
    assert!(g.quest_state(QUEST).objectives[&1].displayed);
    assert!(g.jip.waits.contains_key(&key));

    g.resurrect_coop_player();
    g.world.set_global(NEAR, 0.0).unwrap();
    play(&mut g, SCRIPTED_DEATH_HOLD + 4.0);
    assert!(!g.is_dead(FormId::PLAYER_REF));
    assert_eq!(left(&g), 3.0, "the rest of the run never comes");
    assert_eq!(var(&g, 3), 0.0);
    assert_eq!(g.var(key, 2), Value::ZERO, "the reference is empty again");
    let quest = g.quest_state(QUEST);
    assert!(quest.stages_done.is_empty(), "{:?}", quest.stages_done);
    assert!(!quest.objectives.get(&1).is_some_and(|o| o.displayed));
}

#[test]
fn revive_keeps_a_journal_entry_only_if_another_run_also_added_it() {
    let mut f = fixture_of(WAITING);
    f.data.quests.get_mut(&QUEST).unwrap().name = Some("Fuse".into());
    for later in [false, true] {
        let mut g = game(&f, true);
        play_until_dead(&mut g);
        assert!(g.quest_state(QUEST).journal_added);
        if later {
            assert!(g.set_objective(QUEST, 2, Some(true), None));
            assert!(g.set_objective(QUEST, 2, Some(false), None));
        }
        g.resurrect_coop_player();
        assert_eq!(g.quest_state(QUEST).journal_added, later);
    }
}

#[test]
fn completing_unseen_objectives_does_not_replace_the_pre_kill_answer() {
    let f = fixture_of(WAITING);
    let mut g = game(&f, true);
    let previous = g.other.last_current_objective;
    play_until_dead(&mut g);
    g.run_source("CompleteAllObjectives SynthFuseQuest", Default::default()).unwrap();
    assert_eq!(g.other.last_current_objective, 1);
    g.resurrect_coop_player();
    assert_eq!(g.other.last_current_objective, previous);
    assert!(g.quest_state(QUEST).objectives[&2].completed);
}

#[test]
fn revive_undoes_only_the_killing_runs_first_objective_touch() {
    let f = fixture_of(WAITING);
    for later in [false, true] {
        let mut g = game(&f, true);
        let previous = g.other.last_current_objective;
        play_until_dead(&mut g);
        assert_eq!(g.other.last_current_objective, 1);
        if later {
            // A first touch counts even when it leaves both flags false.
            assert!(g.set_objective(QUEST, 2, Some(false), None));
        }
        g.resurrect_coop_player();
        assert_eq!(g.other.last_current_objective, if later { 2 } else { previous });
        let state = g.quest_state(QUEST);
        assert!(!state.objectives.contains_key(&1));
        assert_eq!(state.objectives.contains_key(&2), later);
    }
}

#[test]
fn resetting_a_waiting_killer_drops_its_continuation() {
    let f = fixture_of(WAITING);
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    let key = InstKey::Quest { quest: QUEST };
    assert!(g.jip.waits.contains_key(&key));
    g.run_source("ResetQuest SynthFuseQuest", Default::default()).unwrap();
    g.store_raw(key, Some(SCRIPT), 1, Value::Num(9.0));
    g.world.set_global(NEAR, 0.0).unwrap();
    g.resurrect_coop_player();
    assert!(!g.jip.waits.contains_key(&key));
    play(&mut g, 5.0);
    assert!(!g.quest_state(QUEST).stages_done.contains(&30));
    assert_eq!(left(&g), 9.0);
}

#[test]
fn what_the_script_does_after_its_wait_is_undone_to_what_others_left() {
    let f = fixture_of(WAITING);
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    g.run_source("set SynthFuseQuest.left to 5", Default::default()).unwrap();
    assert!(g.set_stage(QUEST, 40));
    play(&mut g, 4.0);
    assert_eq!(left(&g), 7.0, "the script went on after its wait");
    assert!(g.quest_state(QUEST).stages_done.contains(&30));

    g.resurrect_coop_player();
    assert_eq!(left(&g), 5.0);
    assert_eq!(g.quest_state(QUEST).stages_done.into_iter().collect::<Vec<_>>(), [40]);
}

/// The run that killed is over when all its blocks are.
#[test]
fn a_later_block_of_the_same_run_is_the_scripts_own_work() {
    let f = fixture_of(
        "scn SynthFuseScript\nint left\nfloat fuse\nint done\nBegin GameMode\n\
if SynthNear == 1 && done == 0\nset left to 3\nplayer.KillActor\nset done to 1\nendif\nEnd\n\
Begin GameMode\nif done == 1\nset left to 0\nStopQuest SynthFuseQuest\nendif\nEnd\n",
    );
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    assert_eq!(left(&g), 0.0);
    assert!(!g.quest_state(QUEST).running);
    revive(&mut g);
    assert_eq!(var(&g, 3), 0.0);
}

/// A script with no guard: it kills and zeroes its counter again in every run.
const UNGUARDED: &str = "scn SynthFuseScript\nint left\nfloat fuse\nint done\nBegin GameMode\n\
if SynthNear == 1\nset left to 3\nplayer.KillActor\nset left to 0\nendif\nEnd\n";

#[test]
fn an_unguarded_teardown_in_later_runs_is_undone() {
    let f = fixture_of(UNGUARDED);
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    play(&mut g, 3.0);
    assert_eq!(left(&g), 0.0);
    revive(&mut g);
}

#[test]
fn a_teardown_in_the_run_after_the_kill_is_undone() {
    let f = fixture_of(
        "scn SynthFuseScript\nint left\nfloat fuse\nint done\nBegin GameMode\n\
if player.GetDead == 1\nset left to 0\nStopQuest SynthFuseQuest\n\
elseif SynthNear == 1\nset left to 3\nplayer.KillActor\nendif\nEnd\n",
    );
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    assert_eq!(left(&g), 3.0, "the run that killed left all as it was");
    assert!(g.quest_state(QUEST).running);
    play(&mut g, 3.0);
    assert_eq!(left(&g), 0.0);
    assert!(!g.quest_state(QUEST).running, "the next run stopped the quest");
    revive(&mut g);
}

/// What others change between two runs of the killing script stays, also when its next run
/// writes over it.
#[test]
fn a_change_between_two_runs_of_the_killing_script_stays() {
    let f = fixture_of(UNGUARDED);
    for (line, back) in [("set SynthFuseQuest.left to 5", 5.0), ("set SynthFuseQuest.left to SynthFuseQuest.left - 1", 2.0)] {
        let mut g = game(&f, true);
        play_until_dead(&mut g);
        play(&mut g, 1.5);
        g.run_source(line, Default::default()).unwrap();
        assert!(g.set_stage(QUEST, 20));
        assert_ne!(left(&g), 0.0, "{line}");
        play(&mut g, 1.5);
        assert_eq!(left(&g), 0.0, "the script ran again");
        g.resurrect_coop_player();
        assert_eq!(left(&g), back, "{line}");
        assert!(g.quest_state(QUEST).stages_done.contains(&20));
    }
}

/// An event block of the killing script is caused by others: what it does stays.
#[test]
fn what_an_event_block_of_the_killing_script_does_stays() {
    let f = fixture_of(
        "scn SynthFuseScript\nint left\nfloat fuse\nint done\nBegin GameMode\n\
if SynthNear == 1\nset left to 3\nplayer.KillActor\nset left to 0\nendif\nEnd\n\
Begin OnActivate\nset done to 1\nEnd\n",
    );
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    play(&mut g, 1.5);
    let key = InstKey::Quest { quest: QUEST };
    let context = RunCtx { quest: Some(QUEST), ..Default::default() };
    assert!(g.run_event(key, SCRIPT, event::ON_ACTIVATE, None, context));
    play(&mut g, 1.5);
    revive(&mut g);
    assert_eq!(var(&g, 3), 1.0);
}

#[test]
fn an_item_hold_blocks_menu_ticks_but_allows_activation() {
    let f = fixture_of(
        "scn SynthFuseScript\nint left\nBegin MenuMode\nset left to 3\nplayer.KillActor\nset left to 0\nEnd\n\
Begin OnActivate\nset left to 7\nEnd\n",
    );
    let mut g = game(&f, true);
    let key = InstKey::Item { holder: FormId::PLAYER_REF, item: FormId(0x902) };
    let ctx = RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() };
    assert!(g.run_event(key, SCRIPT, event::MENU_MODE, None, ctx));
    assert!(g.is_dead(FormId::PLAYER_REF));
    g.resurrect_coop_player();
    assert_eq!(g.var(key, 1), Value::Num(3.0));
    assert!(!g.run_event(key, SCRIPT, event::MENU_MODE, None, ctx));
    assert!(g.run_event(key, SCRIPT, event::ON_ACTIVATE, None, ctx));
    assert_eq!(g.var(key, 1), Value::Num(7.0));
    assert!(!g.is_dead(FormId::PLAYER_REF));
}

#[test]
fn loading_while_down_cannot_restore_the_previous_games_kill() {
    let f = fixture();
    let mut g = game(&f, true);
    play_to_the_blast(&mut g);
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut loaded = fnv_extender::restore(&f.data, world, GameConfig::default(), &g.snapshot()).unwrap();
    loaded.set_coop_game(true);
    assert!(loaded.scripted_death.is_none());
    loaded.resurrect_coop_player();
    assert!(!loaded.quest_state(QUEST).running);
    assert_eq!(left(&loaded), 0.0);
    assert!(loaded.scripted_holds.is_empty());
}

#[test]
fn a_later_quest_delay_wins_over_the_killing_runs_change() {
    let f = fixture_with_result(SOURCE, "player.KillActor\nSetQuestDelay SynthFuseQuest 4\n");
    for later in [None, Some(7.0)] {
        let mut g = game(&f, true);
        g.quest(QUEST).delay = Some(2.0);
        assert!(g.set_stage(QUEST, 10));
        assert_eq!(g.quest_state(QUEST).delay, Some(4.0));
        if let Some(delay) = later {
            g.quest(QUEST).delay = Some(delay);
        }
        g.resurrect_coop_player();
        assert_eq!(g.quest_state(QUEST).delay, later.or(Some(2.0)));
    }
}

#[test]
fn a_rolled_back_stage_never_enters_a_guests_save_or_blocks_the_next_offer() {
    let mut f = fixture_of(WAITING);
    f.data.quests.get_mut(&QUEST).unwrap().flags |= fnv_game::quest::ALLOW_REPEATED_STAGES;
    let mut g = game(&f, true);
    let guest = fnv_game::coop_joint::JointGuest { character: 7, on: true, ..Default::default() };
    g.coop_joint_guests.insert(FormId(0x904), guest);
    play_until_dead(&mut g);
    assert!(g.quest_state(QUEST).stages_done.contains(&20));
    assert!(g.take_joint_offers().is_empty());
    assert!(!g.coop_presence.was_there(QUEST, 20, 7));
    assert!(g.set_stage(QUEST, 20), "an independent repeat runs but still has no lasting done bit");
    assert!(g.take_joint_offers().is_empty());
    assert!(g.set_stage(QUEST, 40));
    let offers = g.take_joint_offers();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].stage, 40);
    assert!(offers[0].prior.is_empty());
    let mut client = game(&f, true);
    let own = client.quests.clone();
    client.take_joint_offer(&own, &offers[0]).unwrap();
    assert!(client.player.claims.claimed(QUEST, 40));
    assert!(!client.player.claims.claimed(QUEST, 20));
    g.resurrect_coop_player();
    assert!(!g.snapshot().coop_presence.was_there(QUEST, 20, 7));
    assert_eq!(g.quest_state(QUEST).stages_done.into_iter().collect::<Vec<_>>(), [40]);
    assert!(g.set_stage(QUEST, 20));
    assert_eq!(g.take_joint_offers()[0].prior, [40]);
}

#[test]
fn reversible_endings_do_not_latch_on_guests_or_count_twice() {
    use fnv_game::misc_stats::QUESTS_COMPLETED;
    for failed in [true, false] {
        let mut f = fixture();
        let flag = if failed { fnv_game::quest::STAGE_FAIL } else { fnv_game::quest::STAGE_COMPLETE };
        let stages = &mut f.data.quests.get_mut(&QUEST).unwrap().stages;
        stages.get_mut(&10).unwrap()[0].flags = flag;
        stages.get_mut(&20).unwrap()[0].flags = flag;
        let mut g = game(&f, true);
        g.coop_rewards.on = true;
        let count = g.misc_stat(QUESTS_COMPLETED);
        assert!(g.set_stage(QUEST, 10));
        assert!(g.story_view().quests[&QUEST].ended);
        assert!(g.coop_rewards.ended.is_empty(), "an irreversible QuestEnded escaped");
        g.resurrect_coop_player();
        assert!(!g.story_view().quests[&QUEST].ended);
        assert_eq!(g.misc_stat(QUESTS_COMPLETED), count);
        assert!(g.set_stage(QUEST, 20));
        assert_eq!(g.coop_rewards.ended, [(QUEST, failed)]);
        assert_eq!(g.misc_stat(QUESTS_COMPLETED), if failed { count } else { count + 1.0 });
    }
}

#[test]
fn explicit_outcomes_while_down_survive_an_earlier_temporary_ending() {
    let f = fixture();
    for (command, failed) in [("CompleteQuest", false), ("FailQuest", true)] {
        let mut g = game(&f, true);
        g.coop_rewards.on = true;
        assert!(g.set_stage(QUEST, 10));
        assert!(g.quest_state(QUEST).failed);
        assert!(g.coop_rewards.ended.is_empty());
        let count = g.misc_stat(fnv_game::misc_stats::QUESTS_COMPLETED);
        g.coop_rewards.gain(g.frame, 0.0, 7);
        for _ in 0..2 {
            g.run_source(&format!("{command} SynthFuseQuest"), Default::default()).unwrap();
        }
        g.resurrect_coop_player();
        let q = g.quest_state(QUEST);
        assert!(q.completed);
        assert_eq!(q.failed, failed);
        assert_eq!(g.coop_rewards.ended, [(QUEST, failed)]);
        assert_eq!(g.misc_stat(fnv_game::misc_stats::QUESTS_COMPLETED), if failed { count } else { count + 1.0 });
        if !failed {
            let due = g.coop_rewards.due(g.frame + fnv_game::coop_rewards::AFTER);
            assert_eq!(due.len(), 1);
            assert_eq!((due[0].quest, due[0].caps), (QUEST, 7));
        }
    }
}

#[test]
fn a_lasting_success_pays_once_after_the_killing_success_window_closed() {
    use fnv_game::coop_rewards::{AFTER, CAPS};
    use fnv_game::misc_stats::QUESTS_COMPLETED;
    use fnv_game::quest::STAGE_COMPLETE;
    let mut f = fixture_with_extra(SOURCE, "player.KillActor\n", |table, q| {
        q.push(sub(b"INDX", 50i16.to_le_bytes().to_vec()));
        q.push(sub(b"QSDT", vec![STAGE_COMPLETE]));
        q.extend(script_unit(table, 0, "player.AddItem SynthPay 7\n"));
        top(b"MISC", &record(b"MISC", 0, CAPS.0, &[sub(b"EDID", z("SynthPay")), sub(b"DATA", vec![0; 8])]))
    });
    f.data.quests.get_mut(&QUEST).unwrap().stages.get_mut(&10).unwrap()[0].flags = STAGE_COMPLETE;
    let mut g = game(&f, true);
    g.coop_rewards.on = true;
    let count = g.misc_stat(QUESTS_COMPLETED);
    assert!(g.set_stage(QUEST, 10));
    g.frames(AFTER);
    assert!(g.is_dead(FormId::PLAYER_REF) && g.quest_state(QUEST).completed);
    assert!(g.coop_rewards.due(g.frame).is_empty());
    assert!(g.coop_rewards.ended.is_empty());

    assert!(g.set_stage(QUEST, 50));
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, CAPS).unwrap(), 7);
    g.resurrect_coop_player();
    assert!(g.quest_state(QUEST).completed && !g.quest_state(QUEST).failed);
    assert_eq!(g.misc_stat(QUESTS_COMPLETED), count + 1.0);
    assert_eq!(g.coop_rewards.ended, [(QUEST, false)]);
    let due = g.coop_rewards.due(g.frame + AFTER);
    assert_eq!(due.len(), 1);
    assert_eq!((due[0].quest, due[0].caps), (QUEST, 7));
    assert!(g.coop_rewards.due(g.frame + 2 * AFTER).is_empty());
}

#[test]
fn a_self_reset_cannot_leave_the_killing_wait_on_a_new_instance() {
    let f = fixture_of("scn SynthFuseScript\nBegin GameMode\nif SynthNear == 1\nplayer.KillActor\nResetQuest SynthFuseQuest\nScriptWait 1\nset SynthBeeps to 9\nendif\nEnd\n");
    let mut g = game(&f, true);
    play_until_dead(&mut g);
    let key = InstKey::Quest { quest: QUEST };
    assert!(g.jip.waits.contains_key(&key));
    assert!(!g.instances.contains_key(&key));
    g.resurrect_coop_player();
    assert!(!g.jip.waits.contains_key(&key));
    g.world.set_global(NEAR, 0.0).unwrap();
    play(&mut g, 2.0);
    assert_eq!(glob(&g, BEEPS), 0.0);
}

#[test]
fn the_next_copy_of_an_item_keeps_its_own_state_and_can_run() {
    let holder = FormId::PLAYER_REF;
    let key = InstKey::Item { holder, item: TOKEN };
    for command in ["RemoveMe", "DropMe"] {
        let mut f = fixture_of(&format!("scn SynthFuseScript\nint left\nBegin OnAdd\nset left to 3\nplayer.KillActor\nset left to 0\nEnd\nBegin OnEquip\n{command}\nEnd\nBegin GameMode\nset SynthBeeps to 1\nEnd\n"));
        f.data.form_script.insert(TOKEN, SCRIPT);
        for revived in [false, true] {
            let mut g = game(&f, true);
            g.world.add_item(holder, TOKEN, 1).unwrap();
            assert!(g.item_event(holder, TOKEN, event::ON_ADD, Some(Value::Ref(holder.0))));
            assert!(g.is_dead(holder));
            if revived {
                g.resurrect_coop_player();
                assert!(g.scripted_holds.contains_key(&key));
            }
            assert!(g.item_event(holder, TOKEN, event::ON_EQUIP, Some(Value::Ref(holder.0))));
            assert!(!g.instances.contains_key(&key));
            g.world.add_item(holder, TOKEN, 1).unwrap();
            g.mark_run(key, Some(SCRIPT));
            if !revived {
                g.resurrect_coop_player();
            }
            assert_eq!(g.var(key, 1), Value::ZERO);
            assert!(g.run_event(key, SCRIPT, event::GAME_MODE, None, Default::default()));
            assert_eq!(glob(&g, BEEPS), 1.0);
        }
    }
}

#[test]
fn a_normal_raise_keeps_progress_for_the_original_character_and_shares_gains_once() {
    use fnv_game::misc_stats::QUESTS_COMPLETED;
    let mut f = fixture_with_result(SOURCE, "player.KillActor\nSetStage SynthFuseQuest 20\nRewardXP 13\n");
    f.data.quests.get_mut(&QUEST).unwrap().stages.get_mut(&10).unwrap()[0].flags = fnv_game::quest::STAGE_COMPLETE;
    let mut g = game(&f, true);
    g.coop_rewards.on = true;
    let guest = fnv_game::coop_joint::JointGuest { character: 7, on: true, ..Default::default() };
    let actor = FormId(0x904);
    g.coop_joint_guests.insert(actor, guest);
    let count = g.misc_stat(QUESTS_COMPLETED);
    assert!(g.set_stage(QUEST, 10));
    assert!(g.is_dead(FormId::PLAYER_REF));
    let offers = g.take_joint_offers();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].stage, 10, "the killing stage itself already stood before the kill");
    assert!(g.coop_rewards.ended.is_empty());
    let saved = g.snapshot();
    assert_eq!(saved.player.misc_stats[&QUESTS_COMPLETED], count + 1.0);
    assert!(saved.coop_presence.was_there(QUEST, 20, 7));
    assert!(!g.coop_presence.was_there(QUEST, 20, 7));
    let replacement = FormId(0x905);
    g.coop_joint_guests.insert(actor, fnv_game::coop_joint::JointGuest { character: 8, ..guest });
    g.coop_joint_guests.insert(replacement, guest);
    g.resurrect_actor(FormId::PLAYER_REF, true);
    assert_eq!(g.misc_stat(QUESTS_COMPLETED), count + 1.0);
    assert_eq!(g.coop_rewards.ended, [(QUEST, false)]);
    let offers = g.take_joint_offers();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].stage, 20);
    assert_eq!(offers[0].to, [replacement]);
    assert_eq!(offers[0].prior, [10]);
    assert!(g.coop_presence.was_there(QUEST, 20, 7));
    assert!(!g.coop_presence.was_there(QUEST, 20, 8));
    let due = g.coop_rewards.due(g.frame + fnv_game::coop_rewards::AFTER);
    assert_eq!(due.len(), 1);
    assert_eq!((due[0].quest, due[0].xp), (QUEST, 13.0));
}
