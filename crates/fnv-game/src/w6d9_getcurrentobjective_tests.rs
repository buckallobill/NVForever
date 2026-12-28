use crate::common::*;
use crate::game::{Game, GameConfig, RunCtx};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const QUST: u32 = 0x901;

fn make_game() -> (GameData, FormStore, RefTable) {
    let q = record(
        b"QUST",
        0,
        QUST,
        &[
            sub(b"EDID", z("W6D9CurObjQ")),
            sub(b"DATA", vec![0u8; 8]),
            sub(b"QOBJ", 30i32.to_le_bytes().to_vec()),
            sub(b"NNAM", z("Obj 30")),
            sub(b"QOBJ", 10i32.to_le_bytes().to_vec()),
            sub(b"NNAM", z("Obj 10")),
        ],
    );
    let bytes = [tes4(), top(b"QUST", &q)].concat();
    let plugins = vec![Plugin::parse(&bytes, "W6d9Test.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let placed = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &placed);
    (data, forms, placed)
}

fn num_q(g: &mut Game, body: &str) -> f64 {
    let src = format!("Begin Function {{ }}
SetFunctionValue ({body})
End
");
    match g.run_query(&src, RunCtx::default()).unwrap() {
        XVal::Num(x) => x,
        other => panic!("expected Num, got {other:?}"),
    }
}

#[test]
fn getcurrentobjective_defaults_to_zero_and_retains_last_index() {
    let (data, forms, placed) = make_game();
    let world = World::new(&forms, &placed, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());

    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 0.0);

    g.run_query(
        "Begin Function { }
StartQuest W6D9CurObjQ
SetObjectiveDisplayed W6D9CurObjQ 30 1
SetObjectiveDisplayed W6D9CurObjQ 10 1
ForceActiveQuest W6D9CurObjQ
End
",
        RunCtx::default(),
    ).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 10.0);

    g.run_query("Begin Function { }
SetObjectiveCompleted W6D9CurObjQ 30 1
SetObjectiveCompleted W6D9CurObjQ 10 1
End
", RunCtx::default()).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 10.0);

    g.run_query("Begin Function { }
ClearActiveQuest
End
", RunCtx::default()).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 10.0);
}

#[test]
fn getcurrentobjective_tracks_updates_without_prior_polling() {
    let (data, forms, placed) = make_game();
    let world = World::new(&forms, &placed, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());

    // Display and complete all objectives before the very first GetCurrentObjective call.
    g.run_query(
        "Begin Function { }
StartQuest W6D9CurObjQ
ForceActiveQuest W6D9CurObjQ
SetObjectiveDisplayed W6D9CurObjQ 30 1
SetObjectiveDisplayed W6D9CurObjQ 10 1
SetObjectiveCompleted W6D9CurObjQ 30 1
SetObjectiveCompleted W6D9CurObjQ 10 1
ClearActiveQuest
End
",
        RunCtx::default(),
    ).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 10.0);

    // Also verify SetCurrentQuest updates sticky objective without polling before completion.
    let (data2, forms2, placed2) = make_game();
    let world2 = World::new(&forms2, &placed2, SimConfig::default());
    let mut g2 = Game::new(&data2, world2, GameConfig::default());
    g2.run_query(
        "Begin Function { }
StartQuest W6D9CurObjQ
SetObjectiveDisplayed W6D9CurObjQ 30 1
SetCurrentQuest W6D9CurObjQ
SetObjectiveCompleted W6D9CurObjQ 30 1
End
",
        RunCtx::default(),
    ).unwrap();
    assert_eq!(num_q(&mut g2, "GetCurrentObjective"), 30.0);
}

#[test]
fn getcurrentobjective_is_the_objective_first_touched_most_recently() {
    let (data, forms, placed) = make_game();
    let world = World::new(&forms, &placed, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());
    let run = |g: &mut Game, body: &str| {
        g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap();
    };

    run(&mut g, "StartQuest W6D9CurObjQ\nForceActiveQuest W6D9CurObjQ");
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 0.0, "nothing touched yet");

    // [observed: p55e_current_objective_9868] the one shown last, not the lowest index
    run(&mut g, "SetObjectiveDisplayed W6D9CurObjQ 10 1");
    run(&mut g, "SetObjectiveDisplayed W6D9CurObjQ 30 1");
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);

    // [hypothesis: #9930] touching one again, showing it again included, does not count
    run(&mut g, "SetObjectiveDisplayed W6D9CurObjQ 10 0");
    run(&mut g, "SetObjectiveDisplayed W6D9CurObjQ 10 1");
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);

    // [observed] hiding or completing does not change the answer, even with none left open
    run(&mut g, "SetObjectiveDisplayed W6D9CurObjQ 30 0");
    run(&mut g, "SetObjectiveCompleted W6D9CurObjQ 10 1");
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);
}

#[test]
fn getcurrentobjective_stays_at_the_last_of_a_reset_that_touched_every_objective() {
    // [hypothesis: #9930] the first probe (p55c_objective_links_9868): a reset step touched
    // every objective, the last one last, and the answer stayed there while they were shown
    // again, the last one included
    let (data, forms, placed) = make_game();
    let world = World::new(&forms, &placed, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());
    g.run_query(
        "Begin Function { }
StartQuest W6D9CurObjQ
ForceActiveQuest W6D9CurObjQ
SetObjectiveDisplayed W6D9CurObjQ 10 0
SetObjectiveDisplayed W6D9CurObjQ 30 0
SetObjectiveDisplayed W6D9CurObjQ 10 1
SetObjectiveDisplayed W6D9CurObjQ 30 1
SetObjectiveDisplayed W6D9CurObjQ 10 1
End
",
        RunCtx::default(),
    ).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);
}
/// Shows 10 and then 30 and makes the quest the active one: the answer is 30 (the one first
/// touched most recently), where the active quest's lowest open objective is 10.
fn shown_10_then_30(data: &GameData, forms: &FormStore, placed: &RefTable) -> crate::game::GameSnapshot {
    let world = World::new(forms, placed, SimConfig::default());
    let mut g = Game::new(data, world, GameConfig::default());
    g.run_query(
        "Begin Function { }\nStartQuest W6D9CurObjQ\nSetObjectiveDisplayed W6D9CurObjQ 10 1\nSetObjectiveDisplayed W6D9CurObjQ 30 1\nForceActiveQuest W6D9CurObjQ\nEnd\n",
        RunCtx::default(),
    )
    .unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);
    let snap = g.snapshot();
    // Through the save's serialised form.
    serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap()
}

/// A load as the engine makes one: the game from the snapshot, then the active quest put
/// back with its refresh (nvf-play `DataState::restore_active_quest`).
fn load<'a>(data: &'a GameData, forms: &'a FormStore, placed: &'a RefTable, snap: &crate::game::GameSnapshot) -> Game<'a> {
    let world = World::restore(forms, placed, &snap.sim).unwrap();
    let mut g = Game::restore(data, world, GameConfig::default(), snap).unwrap();
    g.ui.active_quest = Some(fnv_sim::FormId(QUST));
    g.refresh_current_objective();
    g
}

/// #9930: the answer is kept in a save, so a load answers as before it, not the active
/// quest's lowest open objective; a refresh after the load's own one works as before.
#[test]
fn getcurrentobjective_is_kept_in_a_save() {
    let (data, forms, placed) = make_game();
    let snap = shown_10_then_30(&data, &forms, &placed);
    assert_eq!(snap.current_objective, Some(30));
    let mut g = load(&data, &forms, &placed, &snap);
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0, "the saved answer, not the lowest open one");
    g.refresh_current_objective();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 10.0, "a later refresh (a test's Given, an import) is not held back");
}

/// #9930: a save from before the answer was kept still loads, and answers the active
/// quest's lowest open objective, as such saves did.
#[test]
fn an_older_save_without_the_answer_gives_the_lowest_open_objective() {
    let (data, forms, placed) = make_game();
    let mut snap = shown_10_then_30(&data, &forms, &placed);
    snap.current_objective = None;
    let json = serde_json::to_value(&snap).unwrap();
    assert!(json.get("current_objective").is_none(), "an older save has no such field");
    let snap: crate::game::GameSnapshot = serde_json::from_value(json).unwrap();
    let mut g = load(&data, &forms, &placed, &snap);
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 10.0);
}

/// #9930: CompleteAllObjectives completes objectives that were never shown, and none of
/// those becomes the answer [hypothesis: the capture p55e did not cover it]. Before, the
/// last never-shown one in the record's order (10 here) did.
#[test]
fn complete_all_objectives_does_not_make_a_never_shown_objective_the_answer() {
    let (data, forms, placed) = make_game();
    let world = World::new(&forms, &placed, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());
    g.run_query("Begin Function { }\nStartQuest W6D9CurObjQ\nSetObjectiveDisplayed W6D9CurObjQ 30 1\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);
    g.run_query("Begin Function { }\nCompleteAllObjectives W6D9CurObjQ\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(num_q(&mut g, "GetObjectiveCompleted W6D9CurObjQ 10"), 1.0, "the never-shown one is completed");
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0, "and is not the answer");
    // Shown afterwards, it is touched already: showing it again does not count (p55c).
    g.run_query("Begin Function { }\nSetObjectiveDisplayed W6D9CurObjQ 10 1\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(num_q(&mut g, "GetCurrentObjective"), 30.0);
}
