//! A script fails: the `RuntimeScriptError` handler runs once with the message, and a
//! handler that fails itself does not run again (#9156).
use crate::common;

use crate::game::{Game, GameConfig, RunCtx};
use crate::trace::EventKind;
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};

fn with_game(test: impl FnOnce(&mut Game)) {
    let bytes = common::tes4();
    let plugins = [Plugin::parse(&bytes, "RuntimeScriptError.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    let mut game = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    test(&mut game);
}

fn prints(game: &Game) -> Vec<String> {
    game.events.iter().filter_map(|e| match &e.kind {
        EventKind::ScriptPrint { text, .. } => Some(text.clone()),
        _ => None,
    }).collect()
}

fn errors(game: &Game) -> Vec<String> {
    game.events.iter().filter_map(|e| match &e.kind {
        EventKind::ScriptError { error, .. } => Some(error.clone()),
        _ => None,
    }).collect()
}

/// A handler of a user-defined event that fails at run time: an endless loop runs out of
/// the step budget.
const FAILING: &str = r#"
Begin Function {}
    SetEventHandler "NvfTestFail" (begin function {}
        while 1
        loop
    end)
End
"#;

/// Make the script fail: its event is dispatched and its handler raises an error, traced
/// as every script error is (`Game::handler_failed`).
fn fail(game: &mut Game) {
    assert_eq!(game.dispatch_event("NvfTestFail", Vec::new(), None), 1);
}

#[test]
fn a_failing_script_runs_the_handler_once_with_its_message() {
    with_game(|game| {
        game.run_query(FAILING, RunCtx::default()).expect("register the failing script");
        game.run_query(r#"
Begin Function {}
    SetEventHandler "RuntimeScriptError" (begin function {string_var msg, int code}
        Print ("heard:" + msg + ":" + $code)
    end)
End
"#, RunCtx::default()).expect("register the handler");
        fail(game);
        let errs = errors(game);
        assert_eq!(errs.len(), 1, "the script fails once: {errs:?}");
        assert!(errs[0].contains("step budget"), "{errs:?}");
        let heard: Vec<String> = prints(game).into_iter().filter(|p| p.starts_with("heard:")).collect();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert!(heard[0].starts_with(&format!("heard:{}:", errs[0])), "{heard:?} for {errs:?}");
        assert!(!game.runtime_error_dispatching);
    });
}

#[test]
fn a_failing_handler_is_not_dispatched_again() {
    with_game(|game| {
        game.run_query(FAILING, RunCtx::default()).expect("register the failing script");
        game.run_query(r#"
Begin Function {}
    SetEventHandler "RuntimeScriptError" (begin function {string_var msg, int code}
        Print ("heard:" + msg)
        while 1
        loop
    end)
End
"#, RunCtx::default()).expect("register the handler");
        fail(game);
        let heard = prints(game).into_iter().filter(|p| p.starts_with("heard:")).count();
        assert_eq!(heard, 1, "the handler runs for the script's error only");
        assert_eq!(errors(game).len(), 2, "the handler's own error is traced: {:?}", errors(game));
        assert!(!game.runtime_error_dispatching);

        // The guard is down again: the next error is heard.
        fail(game);
        assert_eq!(prints(game).into_iter().filter(|p| p.starts_with("heard:")).count(), 2);
    });
}

#[test]
fn no_handler_no_dispatch() {
    with_game(|game| {
        game.run_query(FAILING, RunCtx::default()).expect("register the failing script");
        fail(game);
        assert_eq!(errors(game).len(), 1);
        assert!(!game.runtime_error_wanted());
    });
}
