//! Menu-mode / `page_tick` script step budget tests: large finite `O(N^2)` MCM-style
//! nested `Label`/`GoTo` list sorts in `MenuMode 1013` complete cleanly without hitting
//! the 100,000-step `GameMode` guard; `GameMode`, console commands, and queries keep
//! `GameConfig::max_steps` (even while `time_held()` is true); lowered `cfg.max_steps`
//! applies to ordinary runs while menu runs apply the `MENU_MODE_MAX_STEPS` floor;
//! genuine infinite loops in `MenuMode 1013` still terminate at `MENU_MODE_MAX_STEPS`;
//! and panics inside `page_tick` / `page_menu_event` unwind without leaking `page_menu`
//! or the raised budget.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::codemod::Runtime as CodeModRuntime;
use fnv_game::functions::Ctx;
use fnv_game::game::{menus, Game, GameConfig, RunCtx, MENU_MODE_MAX_STEPS};
use fnv_game::ray::with_caster;
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const QUEST_SORT_MENU: u32 = 0x0100_0800;
const SCRIPT_SORT_MENU: u32 = 0x0100_0801;
const QUEST_SORT_GAME: u32 = 0x0100_0802;
const SCRIPT_SORT_GAME: u32 = 0x0100_0803;
const QUEST_INF_MENU: u32 = 0x0100_0804;
const SCRIPT_INF_MENU: u32 = 0x0100_0805;
const QUEST_PANIC_MENU: u32 = 0x0100_0806;
const SCRIPT_PANIC_MENU: u32 = 0x0100_0807;
const SCRIPT_HEAVY_UDF: u32 = 0x0100_0808;
const SCRIPT_MEDIUM_UDF: u32 = 0x0100_0809;
const QUEST_CONSOLE_IN_MENU: u32 = 0x0100_080A;
const SCRIPT_CONSOLE_IN_MENU: u32 = 0x0100_080B;
const QUEST_SNIPPET_IN_MENU: u32 = 0x0100_080C;
const SCRIPT_SNIPPET_IN_MENU: u32 = 0x0100_080D;
const QUEST_CONSOLE_500_IN_MENU: u32 = 0x0100_080E;
const SCRIPT_CONSOLE_500_IN_MENU: u32 = 0x0100_080F;

const G_MENU_DONE: u32 = 0x0100_0900;
const G_MENU_SWAPS: u32 = 0x0100_0901;
const G_MENU_CHECKS: u32 = 0x0100_0902;
const G_MENU_FIRST: u32 = 0x0100_0903;
const G_MENU_MID: u32 = 0x0100_0904;
const G_MENU_LAST: u32 = 0x0100_0905;
const G_GAME_DONE: u32 = 0x0100_0906;
const G_GAME_CHECKS: u32 = 0x0100_0907;
const G_RUN_SORT: u32 = 0x0100_0908;
const G_RUN_INF: u32 = 0x0100_0909;
const G_AFTER_INF: u32 = 0x0100_090A;
const G_OPEN_EVENT_DONE: u32 = 0x0100_090B;
const G_CONSOLE_DONE: u32 = 0x0100_090C;
const G_SNIPPET_DONE: u32 = 0x0100_090D;
const G_UDF_COMPLETED: u32 = 0x0100_090E;

fn glob_rec(id: u32, name: &str) -> Vec<u8> {
    record(b"GLOB", 0, id & 0xFF_FFFF, &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'l']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())])
}

fn scpt_rec(id: u32, name: &str, src: &str) -> Vec<u8> {
    let bytes = script(&[(0, None, st(0x7FFF, &le16(0)))]);
    let mut subs = unit(0, &bytes, &[], &[]);
    subs.push(sub(b"SCTX", src.as_bytes().to_vec()));
    record(b"SCPT", 0, id & 0xFF_FFFF, &[vec![sub(b"EDID", z(name))], subs].concat())
}

fn quest_rec(id: u32, name: &str, script_id: u32, start_enabled: bool) -> Vec<u8> {
    let flags = if start_enabled { 1u8 } else { 0u8 };
    let data = sub(b"DATA", [vec![flags, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat());
    record(b"QUST", 0, id & 0xFF_FFFF, &[sub(b"EDID", z(name)), sub(b"SCRI", (script_id & 0xFF_FFFF).to_le_bytes().to_vec()), data])
}

/// Generates an O(N^2) nested `Label`/`GoTo` bubble sort over 80 entries (~175k+ VM steps),
/// simulating MCM's `MCMMods` sorting pass.
fn nested_label_sort_body(done_glob: &str, swaps_glob: &str, checks_glob: &str, first_glob: &str, mid_glob: &str, last_glob: &str) -> String {
    format!(
        r#"
  int n
  int i
  int j
  int limit
  int val
  int x
  int y
  int keyA
  int keyB
  int subA
  int subB
  int doSwap
  int swaps
  int checks
  int sumAcc
  int tagAcc
  array_var aMods

  let n := 80
  let limit := n - 1
  let aMods := ar_Construct "array"
  let i := 0
  Label 0
  let val := n - i
  ar_Append aMods val
  let i += 1
  if i < n
    GoTo 0
  endif

  let i := 0
  Label 1
  let j := 0
  Label 2
  let x := aMods[j]
  let y := aMods[j + 1]
  let keyA := x / 10
  let keyB := y / 10
  let subA := x % 10
  let subB := y % 10
  let doSwap := 0
  if keyA > keyB
    let doSwap := 1
  elseif keyA == keyB && subA > subB
    let doSwap := 1
  endif
  if doSwap
    let aMods[j] := y
    let aMods[j + 1] := x
    let swaps += 1
  endif
  let checks += 1
  let sumAcc := sumAcc + keyA + keyB
  let tagAcc := (sumAcc + subA + subB) % 997
  let j += 1
  if j < limit
    GoTo 2
  endif
  let i += 1
  if i < limit
    GoTo 1
  endif

  let {swaps_glob} := swaps
  let {checks_glob} := checks
  let {first_glob} := aMods[0]
  let {mid_glob} := aMods[39]
  let {last_glob} := aMods[79]
  let {done_glob} := 1
"#
    )
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let sort_menu_src = format!(
        "scn McmSortMenuScript\nBegin MenuMode 1013\n  if gRunSort == 0\n    return\n  endif\n  if gRunSort == 2\n    set gAfterInf to 1\n    return\n  endif\n  set gRunSort to 0\n{}\nEnd\n",
        nested_label_sort_body("gMenuDone", "gMenuSwaps", "gMenuChecks", "gMenuFirst", "gMenuMid", "gMenuLast")
    );
    let sort_game_src = format!(
        "scn McmSortGameScript\nBegin GameMode\n  if gRunSort == 0\n    return\n  endif\n  set gRunSort to 0\n{}\nEnd\n",
        nested_label_sort_body("gGameDone", "gMenuSwaps", "gGameChecks", "gMenuFirst", "gMenuMid", "gMenuLast")
    );
    let inf_menu_src = "scn McmInfMenuScript\nBegin MenuMode 1013\n  if gRunInf == 0\n    return\n  endif\n  set gRunInf to 0\n  Label 0\n  GoTo 0\nEnd\n";
    let panic_menu_src = "scn McmPanicMenuScript\nBegin MenuMode 1013\n  let gAfterInf := GetTerrainHeight 0 0\nEnd\n";
    let heavy_udf_src = "scn McmHeavyUdf\nBegin Function { }\n  int k\n  while k < 40000\n    let k += 1\n    if k > 0\n      let k += 0\n    endif\n  loop\n  set gUdfCompleted to 1\n  SetFunctionValue 1\nEnd\n";
    let medium_udf_src = "scn McmMediumUdf\nBegin Function { }\n  int k\n  while k < 300\n    let k += 1\n  loop\n  set gUdfCompleted to 1\n  SetFunctionValue 1\nEnd\n";
    let console_in_menu_src = "scn McmConsoleInMenuScript\nBegin MenuMode 1013\n  string_var sCmd\n  let sCmd := sv_Construct \"int n%rlet n := Call McmHeavyUdf%rset gConsoleDone to n\"\n  Console sCmd\nEnd\n";
    let snippet_in_menu_src = "scn McmSnippetInMenuScript\nBegin MenuMode 1013\n  RunScriptSnippet 0 \"int n%rlet n := Call McmHeavyUdf%rset gSnippetDone to n\"\nEnd\n";
    let console_500_in_menu_src = "scn McmConsole500InMenuScript\nBegin MenuMode 1013\n  string_var sCmd\n  let sCmd := sv_Construct \"int n%rlet n := Call McmMediumUdf%rset gConsoleDone to n\"\n  Console sCmd\nEnd\n";

    let globs = [
        glob_rec(G_MENU_DONE, "gMenuDone"),
        glob_rec(G_MENU_SWAPS, "gMenuSwaps"),
        glob_rec(G_MENU_CHECKS, "gMenuChecks"),
        glob_rec(G_MENU_FIRST, "gMenuFirst"),
        glob_rec(G_MENU_MID, "gMenuMid"),
        glob_rec(G_MENU_LAST, "gMenuLast"),
        glob_rec(G_GAME_DONE, "gGameDone"),
        glob_rec(G_GAME_CHECKS, "gGameChecks"),
        glob_rec(G_RUN_SORT, "gRunSort"),
        glob_rec(G_RUN_INF, "gRunInf"),
        glob_rec(G_AFTER_INF, "gAfterInf"),
        glob_rec(G_OPEN_EVENT_DONE, "gOpenEventDone"),
        glob_rec(G_CONSOLE_DONE, "gConsoleDone"),
        glob_rec(G_SNIPPET_DONE, "gSnippetDone"),
        glob_rec(G_UDF_COMPLETED, "gUdfCompleted"),
    ]
    .concat();
    let scpts = [
        scpt_rec(SCRIPT_SORT_MENU, "McmSortMenuScript", &sort_menu_src),
        scpt_rec(SCRIPT_SORT_GAME, "McmSortGameScript", &sort_game_src),
        scpt_rec(SCRIPT_INF_MENU, "McmInfMenuScript", inf_menu_src),
        scpt_rec(SCRIPT_PANIC_MENU, "McmPanicMenuScript", panic_menu_src),
        scpt_rec(SCRIPT_HEAVY_UDF, "McmHeavyUdf", heavy_udf_src),
        scpt_rec(SCRIPT_MEDIUM_UDF, "McmMediumUdf", medium_udf_src),
        scpt_rec(SCRIPT_CONSOLE_IN_MENU, "McmConsoleInMenuScript", console_in_menu_src),
        scpt_rec(SCRIPT_SNIPPET_IN_MENU, "McmSnippetInMenuScript", snippet_in_menu_src),
        scpt_rec(SCRIPT_CONSOLE_500_IN_MENU, "McmConsole500InMenuScript", console_500_in_menu_src),
    ]
    .concat();
    let qusts = [
        quest_rec(QUEST_SORT_MENU, "McmSortMenuQuest", SCRIPT_SORT_MENU, false),
        quest_rec(QUEST_SORT_GAME, "McmSortGameQuest", SCRIPT_SORT_GAME, false),
        quest_rec(QUEST_INF_MENU, "McmInfMenuQuest", SCRIPT_INF_MENU, false),
        quest_rec(QUEST_PANIC_MENU, "McmPanicMenuQuest", SCRIPT_PANIC_MENU, false),
        quest_rec(QUEST_CONSOLE_IN_MENU, "McmConsoleInMenuQuest", SCRIPT_CONSOLE_IN_MENU, false),
        quest_rec(QUEST_SNIPPET_IN_MENU, "McmSnippetInMenuQuest", SCRIPT_SNIPPET_IN_MENU, false),
        quest_rec(QUEST_CONSOLE_500_IN_MENU, "McmConsole500InMenuQuest", SCRIPT_CONSOLE_500_IN_MENU, false),
    ]
    .concat();
    let plugin = [tes4(), top(b"GLOB", &globs), top(b"SCPT", &scpts), top(b"QUST", &qusts)].concat();
    let plugins = vec![Plugin::parse(&tes4(), "Base.esm".into()).unwrap(), Plugin::parse(&plugin, "MenuBudget.esp".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&p).unwrap(), &j, &refs);
    Fixture { data, forms, refs }
}

fn script_errors(g: &Game<'_>) -> Vec<(String, String)> {
    g.events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::ScriptError { unit, error } => Some((unit.clone(), error.clone())),
            _ => None,
        })
        .collect()
}

fn glob(g: &Game<'_>, id: u32) -> f32 {
    g.world.global(FormId(id)).unwrap()
}

#[test]
fn menumode_1013_page_tick_completes_80_entry_nested_label_sort_without_budget_error() {
    assert_eq!(GameConfig::default().max_steps, 100_000, "default GameMode step budget stays 100_000");
    assert_eq!(MENU_MODE_MAX_STEPS, 500_000, "menu-mode step budget floor stays 500_000");

    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();

    // Verify the exact same O(N^2) nested Label sort exceeds the 100,000-step guard in GameMode,
    // proving the workload is genuinely over the default budget (non-tautological).
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_GAME));
    g.tick();
    let game_errors = script_errors(&g);
    assert_eq!(game_errors.len(), 1, "expected GameMode to hit the 100,000-step guard: {game_errors:?}");
    assert!(
        game_errors[0].1.contains("step budget of 100000 statements exceeded"),
        "expected default 100,000-step budget error in GameMode, got {:?}",
        game_errors[0]
    );
    assert_eq!(glob(&g, G_GAME_DONE), 0.0, "GameMode sort aborted before setting Done");
    assert_eq!(glob(&g, G_GAME_CHECKS), 0.0, "GameMode sort aborted before writing Checks");

    // Reset events and run the identical 80-entry O(N^2) nested Label sort in MenuMode 1013
    // via page_tick(menus::START) (the Pause -> Mods page / StartMenu context).
    g.stop_quest(FormId(QUEST_SORT_GAME));
    g.events.clear();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_MENU));
    g.page_tick(menus::START);

    let menu_errors = script_errors(&g);
    assert!(menu_errors.is_empty(), "expected 0 script errors in MenuMode 1013 page_tick, got {menu_errors:?}");
    assert_eq!(glob(&g, G_MENU_DONE), 1.0, "MenuMode 1013 sort completed cleanly");
    assert_eq!(glob(&g, G_MENU_CHECKS), (79 * 79) as f32, "all 79 * 79 inner loop comparisons executed");
    assert_eq!(glob(&g, G_MENU_SWAPS), (80 * 79 / 2) as f32, "reversed 80-element array required exact N*(N-1)/2 swaps");
    assert_eq!(glob(&g, G_MENU_FIRST), 1.0, "first sorted entry must be 1");
    assert_eq!(glob(&g, G_MENU_MID), 40.0, "40th sorted entry must be 40");
    assert_eq!(glob(&g, G_MENU_LAST), 80.0, "last sorted entry must be 80");

    // Also verify page_menu_event(menus::START, true) (OnMenuOpen 1013 handlers like MCM Extender)
    // and direct StartMenu open (g.menu = Some(menus::START)) get the raised UI budget, while
    // closing back to GameMode restores the 100,000-step guard.
    g.run_query(
        r#"Begin Function { }
SetOnMenuOpenEventHandler (begin function {int iCode}
  int n
  while n < 40000
    let n += 1
    if n > 0
      let n += 0
    endif
  loop
  set gOpenEventDone to iCode
end) 1 1013
End
"#,
        RunCtx::default(),
    )
    .unwrap();
    g.page_menu_event(menus::START, true);
    assert!(script_errors(&g).is_empty(), "OnMenuOpen 1013 handler completed cleanly: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_OPEN_EVENT_DONE), 1013.0);

    // Direct StartMenu (g.menu = Some(1013)) via Game::tick() also completes cleanly.
    g.world.set_global(FormId(G_MENU_DONE), 0.0).unwrap();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.menu = Some(menus::START);
    g.tick();
    assert!(script_errors(&g).is_empty(), "StartMenu tick completed cleanly: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_MENU_DONE), 1.0);
    g.menu = None;

    // Outside menus, GameMode still enforces the 100,000-step budget.
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_GAME));
    g.tick();
    let post_errors = script_errors(&g);
    assert_eq!(post_errors.len(), 1, "expected GameMode to still hit 100,000-step cap after MenuMode: {post_errors:?}");
    assert!(post_errors[0].1.contains("step budget of 100000 statements exceeded"), "{post_errors:?}");
}

#[test]
fn menumode_1013_infinite_label_goto_loop_still_terminates_at_safety_cap() {
    assert_eq!(MENU_MODE_MAX_STEPS, 500_000, "menu-mode step budget floor stays 500_000");

    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();

    g.world.set_global(FormId(G_RUN_INF), 1.0).unwrap();
    g.start_quest(FormId(QUEST_INF_MENU));
    g.page_tick(menus::START);

    let errors = script_errors(&g);
    let expected = format!("step budget of {MENU_MODE_MAX_STEPS} statements exceeded");
    assert_eq!(errors.len(), 1, "expected infinite Label/GoTo loop to abort cleanly: {errors:?}");
    assert!(errors[0].1.contains(&expected), "expected {expected:?}, got {:?}", errors[0]);

    // Subsequent MenuMode 1013 frames still run cleanly with a fresh budget.
    g.stop_quest(FormId(QUEST_INF_MENU));
    g.events.clear();
    g.world.set_global(FormId(G_RUN_SORT), 2.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_MENU));
    g.page_tick(menus::START);
    assert!(script_errors(&g).is_empty(), "subsequent MenuMode 1013 frame had errors: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_AFTER_INF), 1.0, "subsequent MenuMode 1013 script ran with fresh budget");
}

#[test]
fn console_and_queries_keep_configured_step_budget_even_while_time_held() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();
    g.menu = Some(menus::START);
    assert!(g.time_held(), "paused StartMenu holds game time");

    // >100k-step direct query must fail at 100,000 while time_held() is true.
    let direct_over_100k_query = r#"Begin Function { }
int k
while k < 40000
  let k += 1
  if k > 0
    let k += 0
  endif
loop
End
"#;
    let query_err = g.run_query(direct_over_100k_query, RunCtx::default()).expect_err("query must not inherit MENU_MODE_MAX_STEPS while time_held()");
    assert!(query_err.contains("step budget of 100000 statements exceeded"), "unexpected query error: {query_err}");

    // >100k-step nested UDF called from a query must also hit 100,000 while time_held() is true.
    g.events.clear();
    let nested_over_100k_query = r#"Begin Function { }
ref rFn
int n
let rFn := (begin function { }
  int k
  while k < 40000
    let k += 1
    if k > 0
      let k += 0
    endif
  loop
  SetFunctionValue 1
end)
let n := Call rFn
SetFunctionValue n
End
"#;
    let nested_err = g
        .run_query(nested_over_100k_query, RunCtx::default())
        .expect_err("nested query UDF shares the 100,000-step budget while time_held()");
    assert!(nested_err.contains("step budget of 100000 statements exceeded"), "unexpected nested query error: {nested_err}");

    // >100k-step console command (run_source & run_console_line) must also fail at 100,000 while time_held() is true.
    g.events.clear();
    let over_100k_console = "int k\nwhile k < 40000\n  let k += 1\n  if k > 0\n    let k += 0\n  endif\nloop\n";
    g.run_source(over_100k_console, RunCtx::default()).expect("console statement compiles");
    let console_errors = script_errors(&g);
    assert_eq!(console_errors.len(), 1, "expected console run to hit 100,000-step guard while time_held(): {console_errors:?}");
    assert!(console_errors[0].1.contains("step budget of 100000 statements exceeded"), "{console_errors:?}");

    let console_line_err = g
        .run_console_line(over_100k_console, RunCtx::default())
        .expect_err("run_console_line must hit 100,000-step guard while time_held()");
    assert!(console_line_err.contains("step budget of 100000 statements exceeded"), "{console_line_err}");
}

struct StageProbe<F: Fn(&mut Game<'_>) + Send + Sync> {
    ran: AtomicBool,
    f: F,
}

impl<F: Fn(&mut Game<'_>) + Send + Sync> CodeModRuntime for StageProbe<F> {
    fn gameplay_stage(&self, game: &mut Game<'_>, _dt: Option<f32>) {
        self.ran.store(true, Ordering::SeqCst);
        (self.f)(game);
    }

    fn call(&self, _game: &mut Game<'_>, name: &str, _ctx: &Ctx, _args: Vec<XVal>) -> Result<XVal, String> {
        Err(format!("unexpected code-mod call {name}"))
    }
}

#[test]
fn console_and_queries_stay_isolated_inside_active_menu_budget_scope() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();

    // 1. Inside page_tick(menus::START) (`menu_budget_depth > 0`), run_source, run_console_unit_raw
    //    (via run_console_line and eval_console_expression, both direct and nested UDF), and
    //    run_query_with (via run_query, both direct and nested UDF) must ALL suspend menu_budget_depth
    //    and trip VmError::Budget at cfg.max_steps (100,000). Removing MenuBudgetDepthGuard::suspend
    //    from any of these entry points causes these assertions to fail.
    let probe = Arc::new(StageProbe {
        ran: AtomicBool::new(false),
        f: |game: &mut Game<'_>| {
            assert_eq!(game.side_menu(), Some(menus::START), "probe must run inside active page_tick");

            // Confirm MENU_MODE_MAX_STEPS is genuinely active in this scope before testing isolation,
            // and that McmHeavyUdf sets its completion sentinel when allowed to finish.
            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let menu_ok = game
                .run_function(&XVal::Ref(SCRIPT_HEAVY_UDF), None, Vec::new(), None, RunCtx::default())
                .expect("active page_tick scope grants MENU_MODE_MAX_STEPS");
            assert_eq!(menu_ok, XVal::Num(1.0));
            assert_eq!(glob(game, G_UDF_COMPLETED), 1.0, "McmHeavyUdf must set completion sentinel under elevated menu budget");

            let over_100k_stmts = "int k\nwhile k < 40000\n  let k += 1\n  if k > 0\n    let k += 0\n  endif\nloop\n";
            let nested_udf_stmts = "int n\nlet n := Call McmHeavyUdf\nset gSnippetDone to n\n";

            // run_source (direct loop & nested UDF) while menu_budget_depth > 0.
            game.events.clear();
            game.run_source(over_100k_stmts, RunCtx::default()).expect("run_source direct compiles");
            let errs = script_errors(game);
            assert_eq!(errs.len(), 1, "run_source direct must hit 100k inside page_tick: {errs:?}");
            assert!(errs[0].1.contains("step budget of 100000 statements exceeded"), "{errs:?}");

            game.events.clear();
            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            game.run_source(nested_udf_stmts, RunCtx::default()).expect("run_source nested compiles");
            let errs = script_errors(game);
            assert_eq!(errs.len(), 1, "run_source nested UDF must hit 100k inside page_tick: {errs:?}");
            assert!(errs[0].1.contains("step budget of 100000 statements exceeded"), "{errs:?}");
            assert_eq!(glob(game, G_UDF_COMPLETED), 0.0, "McmHeavyUdf inside run_source must abort before completion");

            // run_console_unit_raw via run_console_line (direct & nested UDF) and eval_console_expression.
            let err = game
                .run_console_line(over_100k_stmts, RunCtx::default())
                .expect_err("run_console_line direct must hit 100k inside page_tick");
            assert!(err.contains("step budget of 100000 statements exceeded"), "{err}");

            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let err = game
                .run_console_line("eval (Call McmHeavyUdf)", RunCtx::default())
                .expect_err("run_console_line nested UDF must hit 100k inside page_tick");
            assert!(err.contains("step budget of 100000 statements exceeded"), "{err}");
            assert_eq!(glob(game, G_UDF_COMPLETED), 0.0, "McmHeavyUdf inside run_console_line must abort before completion");

            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let err = game
                .eval_console_expression("Call McmHeavyUdf", RunCtx::default())
                .expect_err("eval_console_expression nested UDF must hit 100k inside page_tick");
            assert!(err.contains("step budget of 100000 statements exceeded"), "{err}");
            assert_eq!(glob(game, G_UDF_COMPLETED), 0.0, "McmHeavyUdf inside eval_console_expression must abort before completion");

            // run_query_with via run_query (direct & nested UDF) while menu_budget_depth > 0.
            let direct_query = "Begin Function { }\nint k\nwhile k < 40000\n  let k += 1\n  if k > 0\n    let k += 0\n  endif\nloop\nEnd\n";
            let err = game
                .run_query(direct_query, RunCtx::default())
                .expect_err("run_query direct must hit 100k inside page_tick");
            assert!(err.contains("step budget of 100000 statements exceeded"), "{err}");

            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let nested_query = "Begin Function { }\nint n\nlet n := Call McmHeavyUdf\nSetFunctionValue n\nEnd\n";
            let err = game
                .run_query(nested_query, RunCtx::default())
                .expect_err("run_query nested UDF must hit 100k inside page_tick");
            assert!(err.contains("step budget of 100000 statements exceeded"), "{err}");
            assert_eq!(glob(game, G_UDF_COMPLETED), 0.0, "McmHeavyUdf inside run_query must abort before completion");

            // Verify outer page_tick menu_budget_depth was restored after all suspended calls.
            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let menu_ok_after = game
                .run_function(&XVal::Ref(SCRIPT_HEAVY_UDF), None, Vec::new(), None, RunCtx::default())
                .expect("menu_budget_depth must be restored after suspended console/query calls");
            assert_eq!(menu_ok_after, XVal::Num(1.0));
            assert_eq!(glob(game, G_UDF_COMPLETED), 1.0, "McmHeavyUdf completes once outer menu budget resumes");
        },
    });
    g.set_code_mod_runtime(Some(probe.clone()));
    g.page_tick(menus::START);
    assert!(probe.ran.load(Ordering::SeqCst), "stage probe must have executed inside page_tick");
    g.set_code_mod_runtime(None);

    // 2. Inside an active MenuMode 1013 block (`menu_budget_depth == 2`, `runs_open == 1`),
    //    `Console "..."` (`run_script_console_source`) must still enforce 100,000 steps.
    g.events.clear();
    g.world.set_global(FormId(G_CONSOLE_DONE), 0.0).unwrap();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.start_quest(FormId(QUEST_CONSOLE_IN_MENU));
    g.page_tick(menus::START);
    let errs = script_errors(&g);
    assert!(
        errs.iter().any(|(_, e)| e.contains("step budget of 100000 statements exceeded")),
        "Console inside MenuMode 1013 must trip 100k budget: {errs:?}"
    );
    assert_eq!(glob(&g, G_CONSOLE_DONE), 0.0, "Console call aborted before setting gConsoleDone");
    assert_eq!(glob(&g, G_UDF_COMPLETED), 0.0, "McmHeavyUdf inside Console must abort before completion");
    g.stop_quest(FormId(QUEST_CONSOLE_IN_MENU));

    // 3. Inside an active MenuMode 1013 block (`menu_budget_depth == 2`, `runs_open == 1`),
    //    `RunScriptSnippet 0 "..."` (`run_source`) must also enforce 100,000 steps.
    g.events.clear();
    g.world.set_global(FormId(G_SNIPPET_DONE), 0.0).unwrap();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.start_quest(FormId(QUEST_SNIPPET_IN_MENU));
    g.page_tick(menus::START);
    let errs = script_errors(&g);
    assert!(
        errs.iter().any(|(_, e)| e.contains("step budget of 100000 statements exceeded")),
        "RunScriptSnippet (run_source) inside MenuMode 1013 must trip 100k budget: {errs:?}"
    );
    assert_eq!(glob(&g, G_SNIPPET_DONE), 0.0, "RunScriptSnippet aborted before setting gSnippetDone");
    assert_eq!(glob(&g, G_UDF_COMPLETED), 0.0, "McmHeavyUdf inside RunScriptSnippet must abort before completion");
    g.stop_quest(FormId(QUEST_SNIPPET_IN_MENU));
}

#[test]
fn lowered_config_max_steps_is_honored_in_ordinary_runs_while_menu_applies_floor() {
    assert_eq!(MENU_MODE_MAX_STEPS, 500_000);

    let f = fixture();
    let mut g = fnv_extender::new_game(
        &f.data,
        World::new(&f.forms, &f.refs, SimConfig::default()),
        GameConfig { max_steps: 500, ..GameConfig::default() },
    );
    g.new_game();

    // Ordinary query honors lowered cfg.max_steps = 500.
    let over_500_query = "Begin Function { }\nint i\nwhile i < 300\n  let i += 1\nloop\nEnd\n";
    let query_err = g.run_query(over_500_query, RunCtx::default()).expect_err("query must honor lowered cfg.max_steps");
    assert!(query_err.contains("step budget of 500 statements exceeded"), "unexpected query error: {query_err}");

    // Ordinary console runs honor lowered cfg.max_steps = 500.
    g.events.clear();
    g.run_source("int i\nwhile i < 300\n  let i += 1\nloop\n", RunCtx::default()).unwrap();
    let console_errors = script_errors(&g);
    assert_eq!(console_errors.len(), 1, "{console_errors:?}");
    assert!(console_errors[0].1.contains("step budget of 500 statements exceeded"), "{console_errors:?}");

    let line_err = g
        .run_console_line("int i\nwhile i < 300\n  let i += 1\nloop\n", RunCtx::default())
        .expect_err("run_console_line must honor lowered cfg.max_steps");
    assert!(line_err.contains("step budget of 500 statements exceeded"), "{line_err}");

    // Ordinary GameMode script honors lowered cfg.max_steps = 500.
    g.events.clear();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_GAME));
    g.tick();
    let game_errors = script_errors(&g);
    assert_eq!(game_errors.len(), 1, "{game_errors:?}");
    assert!(game_errors[0].1.contains("step budget of 500 statements exceeded"), "{game_errors:?}");
    g.stop_quest(FormId(QUEST_SORT_GAME));

    // Inside active page_tick(menus::START) (`menu_budget_depth > 0`), console and query paths
    // STILL honor lowered cfg.max_steps = 500 (including nested UDFs), while MenuMode 1013
    // scripts apply MENU_MODE_MAX_STEPS.
    let probe = Arc::new(StageProbe {
        ran: AtomicBool::new(false),
        f: |game: &mut Game<'_>| {
            // Confirm McmMediumUdf sets its completion sentinel when invoked directly under menu budget.
            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let menu_ok = game
                .run_function(&XVal::Ref(SCRIPT_MEDIUM_UDF), None, Vec::new(), None, RunCtx::default())
                .expect("active page_tick scope grants MENU_MODE_MAX_STEPS over lowered cfg.max_steps");
            assert_eq!(menu_ok, XVal::Num(1.0));
            assert_eq!(glob(game, G_UDF_COMPLETED), 1.0, "McmMediumUdf must set completion sentinel under elevated menu budget");

            let over_500_stmts = "int i\nwhile i < 300\n  let i += 1\nloop\n";

            game.events.clear();
            game.run_source(over_500_stmts, RunCtx::default()).expect("run_source compiles");
            let errs = script_errors(game);
            assert_eq!(errs.len(), 1, "run_source must honor cfg.max_steps=500 inside page_tick: {errs:?}");
            assert!(errs[0].1.contains("step budget of 500 statements exceeded"), "{errs:?}");

            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let err = game
                .run_console_line("eval (Call McmMediumUdf)", RunCtx::default())
                .expect_err("run_console_line nested UDF must honor cfg.max_steps=500 inside page_tick");
            assert!(err.contains("step budget of 500 statements exceeded"), "{err}");
            assert_eq!(glob(game, G_UDF_COMPLETED), 0.0, "McmMediumUdf inside run_console_line must abort before completion at 500");

            game.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
            let err = game
                .run_query("Begin Function { }\nint n\nlet n := Call McmMediumUdf\nSetFunctionValue n\nEnd\n", RunCtx::default())
                .expect_err("run_query nested UDF must honor cfg.max_steps=500 inside page_tick");
            assert!(err.contains("step budget of 500 statements exceeded"), "{err}");
            assert_eq!(glob(game, G_UDF_COMPLETED), 0.0, "McmMediumUdf inside run_query must abort before completion at 500");
        },
    });
    g.set_code_mod_runtime(Some(probe.clone()));
    g.events.clear();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_MENU));
    g.page_tick(menus::START);
    assert!(probe.ran.load(Ordering::SeqCst), "500-step stage probe must run inside page_tick");
    g.set_code_mod_runtime(None);
    assert_eq!(glob(&g, G_MENU_DONE), 1.0, "MenuMode 1013 sort completed under MENU_MODE_MAX_STEPS floor");
    g.stop_quest(FormId(QUEST_SORT_MENU));

    // Console inside MenuMode 1013 (`run_script_console_source`) also honors lowered cfg.max_steps = 500.
    g.events.clear();
    g.world.set_global(FormId(G_CONSOLE_DONE), 0.0).unwrap();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.start_quest(FormId(QUEST_CONSOLE_500_IN_MENU));
    g.page_tick(menus::START);
    let errs = script_errors(&g);
    assert!(
        errs.iter().any(|(_, e)| e.contains("step budget of 500 statements exceeded")),
        "Console inside MenuMode 1013 must honor cfg.max_steps=500: {errs:?}"
    );
    assert_eq!(glob(&g, G_CONSOLE_DONE), 0.0);
    assert_eq!(glob(&g, G_UDF_COMPLETED), 0.0, "McmMediumUdf inside Console must abort before completion at 500");
}

#[test]
fn panic_inside_page_tick_or_page_menu_event_restores_page_menu_and_gamemode_budget() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();

    let panicking_caster = |_: [f32; 3], _: [f32; 3], _: fnv_game::ray::CastKind| -> Option<fnv_game::ray::Hit> {
        panic!("simulated host panic during menu script");
    };

    // 1. Caught panic inside page_tick(menus::START) must restore page_menu, menu_budget_depth,
    //    jip.wait_depth, quest_self_cast_block, depth, and runs_open.
    g.start_quest(FormId(QUEST_PANIC_MENU));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_caster(&panicking_caster, || g.page_tick(menus::START));
    }));
    assert!(res.is_err(), "expected panic from ray caster inside page_tick");
    assert_eq!(g.side_menu(), None, "page_menu must be restored after panic in page_tick");
    assert!(!g.menu_open(menus::START), "MenuMode 1013 must not remain open after panic in page_tick");
    g.stop_quest(FormId(QUEST_PANIC_MENU));

    // Observable check that jip.wait_depth was restored to None by BlockRunGuard:
    // ScriptWait outside a script block (at depth=1 in run_source) must be ignored rather than
    // matching a leaked wait_depth == Some(1) and aborting before the assignment.
    g.world.set_global(FormId(G_AFTER_INF), 0.0).unwrap();
    g.run_source("ScriptWait 1\nset gAfterInf to 99", RunCtx::default()).expect("follow-up run_source compiles");
    assert_eq!(glob(&g, G_AFTER_INF), 99.0, "jip.wait_depth must not leak across caught block panic");

    // 2. Caught panic inside page_menu_event(menus::START, true) must also restore page_menu,
    //    menu_budget_depth, udf, and runs_open.
    g.run_query(
        "Begin Function { }\nSetOnMenuOpenEventHandler (begin function {int iCode}\n  let gOpenEventDone := GetTerrainHeight 0 0\nend) 1 1013\nEnd\n",
        RunCtx::default(),
    )
    .unwrap();
    let res_event = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_caster(&panicking_caster, || {
            let _ = g.page_menu_event(menus::START, true);
        });
    }));
    assert!(res_event.is_err(), "expected panic from ray caster inside page_menu_event");
    assert_eq!(g.side_menu(), None, "page_menu must be restored after panic in page_menu_event");
    assert!(!g.menu_open(menus::START), "MenuMode 1013 must not remain open after panic in page_menu_event");

    // 3. Caught panics inside run_console_line (`run_console_unit_raw`) and run_query
    //    (`run_query_with`), both standalone and nested inside page_tick(menus::START), must not
    //    leak runs_open, depth, udf, or menu_budget_depth.
    let res_console = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_caster(&panicking_caster, || {
            let _ = g.run_console_line("eval (GetTerrainHeight 0 0)", RunCtx::default());
        });
    }));
    assert!(res_console.is_err(), "expected panic inside run_console_line");

    let res_query = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_caster(&panicking_caster, || {
            let _ = g.run_query("Begin Function { }\nSetFunctionValue (GetTerrainHeight 0 0)\nEnd\n", RunCtx::default());
        });
    }));
    assert!(res_query.is_err(), "expected panic inside run_query");

    let nested_panic_probe = Arc::new(StageProbe {
        ran: AtomicBool::new(false),
        f: move |game: &mut Game<'_>| {
            let r1 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_caster(&panicking_caster, || {
                    let _ = game.run_console_line("eval (GetTerrainHeight 0 0)", RunCtx::default());
                });
            }));
            assert!(r1.is_err());

            let r2 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_caster(&panicking_caster, || {
                    let _ = game.run_query("Begin Function { }\nSetFunctionValue (GetTerrainHeight 0 0)\nEnd\n", RunCtx::default());
                });
            }));
            assert!(r2.is_err());

            // Outer page_tick menu budget must still be intact after caught inner console/query panics.
            let ok = game
                .run_function(&XVal::Ref(SCRIPT_HEAVY_UDF), None, Vec::new(), None, RunCtx::default())
                .expect("outer menu budget intact after caught console/query panics");
            assert_eq!(ok, XVal::Num(1.0));
        },
    });
    g.set_code_mod_runtime(Some(nested_panic_probe.clone()));
    g.page_tick(menus::START);
    assert!(nested_panic_probe.ran.load(Ordering::SeqCst));
    g.set_code_mod_runtime(None);
    assert_eq!(g.side_menu(), None);

    // Observable follow-up UDF, console, and GameMode execution confirm runs_open, depth, udf,
    // and menu_budget_depth all remained clean after every caught panic.
    let nested_udf_val = g
        .run_query(
            "Begin Function { }\nref rFn\nint n\nlet rFn := (begin function { }\n  SetFunctionValue 42\nend)\nlet n := Call rFn\nSetFunctionValue n\nEnd\n",
            RunCtx::default(),
        )
        .expect("follow-up nested UDF query succeeds cleanly");
    assert_eq!(nested_udf_val, XVal::Num(42.0));

    let console_val = g
        .run_console_line("eval (6 * 7)", RunCtx::default())
        .expect("follow-up run_console_line succeeds cleanly");
    assert_eq!(console_val.value.as_deref(), Some("42"));

    // Subsequent GameMode tick still enforces the 100,000-step default budget (no leaked menu budget).
    g.events.clear();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.start_quest(FormId(QUEST_SORT_GAME));
    g.tick();
    let post_errors = script_errors(&g);
    assert_eq!(post_errors.len(), 1, "expected GameMode to hit 100,000-step cap after caught menu panics: {post_errors:?}");
    assert!(post_errors[0].1.contains("step budget of 100000 statements exceeded"), "{post_errors:?}");
}

#[test]
fn tick_callbacks_during_time_held_keep_ordinary_budget_while_menu_handlers_get_menu_budget() {
    assert_eq!(GameConfig::default().max_steps, 100_000);
    assert_eq!(MENU_MODE_MAX_STEPS, 500_000);

    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.new_game();
    g.menu = Some(menus::START);
    assert!(g.time_held(), "StartMenu holds game time");

    // 1. SetGameMainLoopCallback (flag 2 = menu mode) inside Game::tick() while time_held() is true
    //    must keep ordinary cfg.max_steps (100,000), NOT MENU_MODE_MAX_STEPS (500,000).
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.run_source("SetGameMainLoopCallback McmHeavyUdf 1 1 2", RunCtx::default()).unwrap();
    g.events.clear();
    g.tick();
    let ml_errors = script_errors(&g);
    assert_eq!(ml_errors.len(), 1, "SetGameMainLoopCallback during time_held() must hit 100k cap: {ml_errors:?}");
    assert!(ml_errors[0].1.contains("step budget of 100000 statements exceeded"), "{ml_errors:?}");
    assert_eq!(glob(&g, G_UDF_COMPLETED), 0.0, "McmHeavyUdf in run_main_loop must abort before completion");
    g.run_source("SetGameMainLoopCallback McmHeavyUdf 0", RunCtx::default()).unwrap();

    // 2. CallAfterFrames (runWhen = 1 = runs in paused menu) inside Game::tick() while time_held() is true
    //    must also keep ordinary cfg.max_steps (100,000), NOT MENU_MODE_MAX_STEPS (500,000).
    g.events.clear();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.run_source("CallAfterFrames 0 McmHeavyUdf 1", RunCtx::default()).unwrap();
    g.tick();
    let delayed_errors = script_errors(&g);
    assert_eq!(delayed_errors.len(), 1, "CallAfter during time_held() must hit 100k cap: {delayed_errors:?}");
    assert!(delayed_errors[0].1.contains("step budget of 100000 statements exceeded"), "{delayed_errors:?}");
    assert_eq!(glob(&g, G_UDF_COMPLETED), 0.0, "McmHeavyUdf in run_delayed must abort before completion");

    // 3. MenuMode blocks, page_tick, page_menu_event, and JIP OnMenuOpen/OnMenuClose handlers
    //    still receive MENU_MODE_MAX_STEPS (500,000).
    g.menu = None;
    g.run_query(
        r#"Begin Function { }
SetOnMenuOpenEventHandler (begin function {int iCode}
  int n
  let n := Call McmHeavyUdf
  set gOpenEventDone to iCode
end) 1 1013
SetOnMenuCloseEventHandler (begin function {int iCode}
  int n
  let n := Call McmHeavyUdf
  set gOpenEventDone to iCode + 1000
end) 1 1013
End
"#,
        RunCtx::default(),
    )
    .unwrap();

    // JIP OnMenuOpen via open_menu(1013)
    g.events.clear();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.open_menu(menus::START);
    assert!(script_errors(&g).is_empty(), "open_menu(1013) OnMenuOpen handler must get MENU_MODE_MAX_STEPS: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_UDF_COMPLETED), 1.0);
    assert_eq!(glob(&g, G_OPEN_EVENT_DONE), 1013.0);

    // JIP OnMenuClose via close_menu()
    g.events.clear();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.close_menu();
    assert!(script_errors(&g).is_empty(), "close_menu() OnMenuClose handler must get MENU_MODE_MAX_STEPS: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_UDF_COMPLETED), 1.0);
    assert_eq!(glob(&g, G_OPEN_EVENT_DONE), 2013.0);

    // page_menu_event(1013, true / false)
    g.events.clear();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.page_menu_event(menus::START, true);
    assert!(script_errors(&g).is_empty(), "page_menu_event open must get MENU_MODE_MAX_STEPS: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_UDF_COMPLETED), 1.0);

    g.events.clear();
    g.world.set_global(FormId(G_UDF_COMPLETED), 0.0).unwrap();
    g.page_menu_event(menus::START, false);
    assert!(script_errors(&g).is_empty(), "page_menu_event close must get MENU_MODE_MAX_STEPS: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_UDF_COMPLETED), 1.0);

    // MenuMode 1013 block via Game::tick() and page_tick(1013)
    g.start_quest(FormId(QUEST_SORT_MENU));
    g.events.clear();
    g.world.set_global(FormId(G_MENU_DONE), 0.0).unwrap();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.menu = Some(menus::START);
    g.tick();
    assert!(script_errors(&g).is_empty(), "MenuMode 1013 tick must get MENU_MODE_MAX_STEPS: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_MENU_DONE), 1.0);
    g.menu = None;

    g.events.clear();
    g.world.set_global(FormId(G_MENU_DONE), 0.0).unwrap();
    g.world.set_global(FormId(G_RUN_SORT), 1.0).unwrap();
    g.page_tick(menus::START);
    assert!(script_errors(&g).is_empty(), "page_tick(1013) must get MENU_MODE_MAX_STEPS: {:?}", script_errors(&g));
    assert_eq!(glob(&g, G_MENU_DONE), 1.0);
}
