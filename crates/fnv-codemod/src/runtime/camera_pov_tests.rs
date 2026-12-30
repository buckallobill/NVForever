//! `camera.set_pov` / `camera.get_pov` in the Luau host (API 0.3 and 0.3.1): the
//! view request reaches the game, the getter reads it back, a refused call is a
//! quiet `false`/`nil`, and a bad view string is a Luau error.

use super::gameplay_tests::WorldFixture;
use super::*;
use std::time::Duration;
use tempfile::tempdir;

fn package(dir: &std::path::Path, id: &str, api: &str, perms: &str, source: &str) -> Package {
    let mod_dir = dir.join("CodeMods").join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(mod_dir.join("mod.luau"), source).unwrap();
    let manifest = format!(
        r#"
id = "{id}"
name = "POV {id}"
version = "0.3.0"
api = "{api}"
runtime = "luau"
scripts = ["mod.luau"]
authors = ["Test"]
license = "MIT"
description = "camera.set_pov test"
permissions = [{perms}]
script-permissions = [{perms}]
function-prefix = "Pov_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

#[test]
fn set_pov_files_the_view_request_and_get_pov_reads_it_back() {
    for api in ["0.3", "0.3.1", "0.4"] {
        let dir = tempdir().unwrap();
        let pkg = package(
            dir.path(),
            &format!("pov-{}", api.replace('.', "")),
            api,
            r#""script.functions", "game.write""#,
            r#"
function on_init()
    assert(camera.get_pov() == "first", "the view reads first person until the engine switches it")
    assert(camera.set_pov("third") == true, "set_pov files the request")
    assert(camera.set_pov("first") == true)
    assert(camera.set_pov("third") == true)
    local ok = pcall(camera.set_pov, "behind")
    assert(not ok, "a view other than first/third is a Luau error")
    assert(not pcall(camera.set_pov, 1))
end
"#,
        );
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert_eq!(
            game.gaps.view_request,
            Some(false),
            "api {api}: the last ask was third person"
        );
    }
}

#[test]
fn a_warned_event_preserves_the_previous_view_request() {
    let dir = tempdir().unwrap();
    let pkg = package(
        dir.path(),
        "pov-retry",
        "0.3",
        r#""game.write", "script.functions", "events""#,
        r#"
local first = true
function on_init() events.subscribe("tick") end
function on_event()
    assert(camera.set_pov("third"))
    if first then
        first = false
        error("cancel view")
    end
end
"#,
    );
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    game.gaps.view_request = Some(true);
    host.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(game.gaps.view_request, Some(true));
    host.gameplay_stage(&mut game, Some(0.016));
    assert_eq!(game.gaps.view_request, Some(false));
}

#[test]
fn game_write_alone_allows_the_raw_view_getter_but_not_the_setter() {
    let dir = tempdir().unwrap();
    let pkg = package(
        dir.path(),
        "pov-legacy",
        "0.3",
        r#""game.write""#,
        r#"
function on_init()
    assert(script.call("IsPC1stPerson") == 1)
    assert(camera.get_pov() == nil)
    assert(camera.set_pov("third") == false)
    for _, name in ipairs({"ToggleFirstPerson", "togglefirstperson"}) do
        local ok, err = pcall(script.call, name, nil, {0})
        assert(not ok and string.find(tostring(err), "script.functions", 1, true), tostring(err))
    end
end
"#,
    );
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(game.gaps.view_request, None);
}

#[test]
fn set_pov_without_game_write_is_a_quiet_no_op() {
    let dir = tempdir().unwrap();
    let pkg = package(
        dir.path(),
        "pov-denied",
        "0.3",
        r#""script.functions""#,
        r#"
function on_init()
    assert(camera.set_pov("third") == false, "a refused call returns false, no error")
    assert(camera.get_pov() == nil, "a refused read returns nil")
end
"#,
    );
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(game.gaps.view_request, None, "nothing was filed");
}

#[test]
fn failed_init_interop_and_repl_leave_the_pending_view_alone() {
    let dir = tempdir().unwrap();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    game.gaps.view_request = Some(true);
    let bad = package(
        dir.path(), "bad-init", "0.3", r#""script.functions", "game.write""#,
        r#"function on_init() assert(camera.set_pov("third")) error("abort init") end"#,
    );
    let err = host.load_package_in_game(&bad, dir.path(), None, &mut game).unwrap_err();
    assert!(format!("{err:#}").contains("abort init"));
    assert_eq!(game.gaps.view_request, Some(true));

    let pkg = package(
        dir.path(), "pov-target", "0.3", r#""script.functions", "game.write", "interop.export""#,
        r#"
function on_init() assert(mod_interop.export_function("switch", "change view")) end
function on_interop_call(_, _, payload)
    assert(camera.set_pov("third"))
    if payload == "fail" then return nil, "abort switch" end
    return "done"
end
"#,
    );
    host.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();
    let mut invoke = |game: &mut Game<'_>, payload: &[u8]| {
        host.invoke_interop_call(
            "caller".into(), "pov-target".into(), "switch".into(),
            payload.to_vec(), CALL_FUEL, Some(game),
        ).0
    };
    assert_eq!(invoke(&mut game, b"fail").unwrap_err().message, "abort switch");
    assert_eq!(game.gaps.view_request, Some(true));
    assert_eq!(invoke(&mut game, b"ok").unwrap(), b"done");
    assert_eq!(game.gaps.view_request, Some(false));

    host.set_dev_mode(true);
    let result = host.eval_repl(
        crate::phase3g::ReplRuntime::Luau, Some("pov-target"),
        r#"assert(camera.set_pov("first")) error("abort repl")"#, Some(&mut game),
    ).unwrap();
    assert!(!result.ok && result.output.contains("abort repl"));
    assert_eq!(game.gaps.view_request, Some(false));
    let result = host.eval_repl(
        crate::phase3g::ReplRuntime::Luau, Some("pov-target"),
        r#"assert(camera.set_pov("first"))"#, Some(&mut game),
    ).unwrap();
    assert!(result.ok, "{}", result.output);
    assert_eq!(game.gaps.view_request, Some(true));
}

#[test]
fn nested_view_requests_follow_the_last_successful_write() {
    let dir = tempdir().unwrap();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let callee = package(
        dir.path(), "pov-inner", "0.3", r#""script.functions", "game.write""#,
        r#"
function on_init() script.register_function("Pov_Switch", {}, "int") end
function on_call() assert(camera.set_pov("third")) return 1 end
"#,
    );
    let caller = package(
        dir.path(), "pov-outer", "0.3", r#""events", "game.write", "script.functions", "save""#,
        r#"
local tick = 0
function on_init() events.subscribe("tick") end
function on_event()
    tick += 1
    assert(camera.set_pov("first"))
    assert(script.call("Pov_Switch") == 1)
    if tick ~= 2 then assert(camera.set_pov("first")) end
    storage.set("reached", tostring(tick))
    if tick == 1 then error("abort caller") end
end
"#,
    );
    host.load_package_in_game(&callee, dir.path(), None, &mut game).unwrap();
    host.load_package_in_game(&caller, dir.path(), None, &mut game).unwrap();
    // Failed outer write, successful outer with only an earlier write, then a later one.
    for (i, first) in [false, false, true].into_iter().enumerate() {
        game.gaps.view_request = Some(!first);
        host.gameplay_stage(&mut game, Some(0.016));
        assert_eq!(
            host.snapshot()["pov-outer"].storage["reached"].as_slice(),
            (i + 1).to_string().as_bytes()
        );
        assert_eq!(game.gaps.view_request, Some(first));
    }
}
