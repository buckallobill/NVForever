//! `SetInteractionDisabled` from a Luau mod through `script.call`: held for the mod's
//! instance, on a host and a guest alike, and gone when the instance ends, however it ends.

use super::gameplay_tests::WorldFixture;
use super::*;
use fnv_sim::FormId;
use std::time::Duration;
use tempfile::tempdir;

const CLOSED: FormId = FormId(0xA01);
const OTHER: FormId = FormId(0xA02);

const SOURCE: &str = r#"
local crash
function on_init()
    script.register_function("Int_Open", {}, "number")
    crash = script.register_function("Int_Crash", {}, "number")
    assert(script.call("GetInteractionDisabled", 0xA01, {}) == 0)
    script.call("SetInteractionDisabled", 0xA01, { 1 })
    assert(script.call("GetInteractionDisabled", 0xA01, {}) == 1)
    assert(script.call("GetInteractionDisabled", 0xA02, {}) == 0)
end
function on_call(id)
    if id == crash then
        -- Swallowing the budget stop runs past the reserve: a real fuel trap.
        while true do pcall(function() while true do end end) end
    end
    script.call("SetInteractionDisabled", 0xA01, { 0 })
    return script.call("GetInteractionDisabled", 0xA01, {})
end
"#;

fn package(dir: &std::path::Path, id: &str, perms: &str, source: &str) -> Package {
    let mod_dir = dir.join("CodeMods").join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(mod_dir.join("mod.luau"), source).unwrap();
    let prefix = if id.ends_with("-two") { "Two_" } else { "Int_" };
    let manifest = format!(
        r#"
id = "{id}"
name = "Interaction {id}"
version = "0.3.0"
api = "0.3"
runtime = "luau"
scripts = ["mod.luau"]
authors = ["Test"]
license = "MIT"
description = "SetInteractionDisabled test"
permissions = [{perms}]
script-permissions = [{perms}]
function-prefix = "{prefix}"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

fn both() -> &'static str {
    r#""script.functions", "game.write""#
}

fn ctx() -> Ctx {
    Ctx {
        unit: "interaction".into(),
        opcode: 0,
        on: None,
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    }
}

#[test]
fn a_luau_mod_turns_the_players_interaction_off_and_on() {
    for guest in [false, true] {
        let dir = tempdir().unwrap();
        let pkg = package(dir.path(), "int-one", both(), SOURCE);
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        game.coop_guest = guest;
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert!(game.player_interaction_disabled(CLOSED), "guest: {guest}");
        assert!(!game.player_interaction_disabled(OTHER), "guest: {guest}");
        let read = host
            .call_function(&mut game, "Int_Open", &ctx(), Vec::new())
            .unwrap();
        assert_eq!(read, XVal::Num(0.0), "guest: {guest}");
        assert!(!game.player_interaction_disabled(CLOSED), "guest: {guest}");
        assert!(game.gaps.mod_interaction_disabled.is_empty());
    }
}

#[test]
fn it_ends_with_the_mod_unloaded_reloaded_or_crashed() {
    let dir = tempdir().unwrap();
    let pkg = package(dir.path(), "int-one", both(), SOURCE);
    let quiet = tempdir().unwrap();
    let quiet_pkg = package(quiet.path(), "int-one", both(), "function on_init() end");
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(game.player_interaction_disabled(CLOSED));

    assert!(host.unload_in_game("int-one", &mut game).unwrap());
    assert!(!game.player_interaction_disabled(CLOSED), "unloaded");

    host.reload_in_game(&pkg, &mut game).unwrap();
    assert!(game.player_interaction_disabled(CLOSED));
    // The same mod again, which no longer asks for it.
    host.reload_in_game(&quiet_pkg, &mut game).unwrap();
    assert!(!game.player_interaction_disabled(CLOSED), "reloaded");

    host.reload_in_game(&pkg, &mut game).unwrap();
    assert!(game.player_interaction_disabled(CLOSED));
    assert!(host
        .call_function(&mut game, "Int_Crash", &ctx(), Vec::new())
        .is_err());
    assert!(!host.gameplay_active("int-one"));
    // A crashed mod is cleared away as the next frame begins.
    host.gameplay_frame(&mut game);
    assert!(!game.player_interaction_disabled(CLOSED), "crashed");
}

#[test]
fn a_mod_that_fails_to_start_leaves_nothing_turned_off() {
    let dir = tempdir().unwrap();
    let pkg = package(
        dir.path(),
        "int-one",
        both(),
        r#"
function on_init()
    script.call("SetInteractionDisabled", 0xA01, { 1 })
    error("boom")
end
"#,
    );
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    assert!(host
        .load_package_in_game(&pkg, dir.path(), None, &mut game)
        .is_err());
    assert!(!game.player_interaction_disabled(CLOSED));
}

#[test]
fn a_scripts_and_another_mods_hold_stay() {
    let dir = tempdir().unwrap();
    let source = r#"
function on_init()
    script.call("SetInteractionDisabled", 0xA01, { 1 })
end
"#;
    let one = package(dir.path(), "int-one", both(), source);
    let two = package(dir.path(), "int-two", both(), source);
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    for pkg in [&one, &two] {
        host.load_package_in_game(pkg, dir.path(), None, &mut game)
            .unwrap();
    }
    assert!(host.unload_in_game("int-one", &mut game).unwrap());
    assert!(game.player_interaction_disabled(CLOSED), "the other mod's");
    game.gaps.interaction_disabled.insert(CLOSED);
    assert!(host.unload_in_game("int-two", &mut game).unwrap());
    assert!(game.player_interaction_disabled(CLOSED), "a script's");
}

#[test]
fn bad_calls_and_missing_permission_are_refused() {
    for (perms, source) in [
        (
            both(),
            r#"
function on_init()
    assert(not pcall(script.call, "SetInteractionDisabled", nil, { 1 }))
    assert(not pcall(script.call, "GetInteractionDisabled", nil, {}))
    assert(not pcall(script.call, "SetInteractionDisabled", 0xA01, {}))
    assert(not pcall(script.call, "SetInteractionDisabled", 0xA01, { "yes" }))
    -- Its neighbours stay outside the mod API.
    assert(not pcall(script.call, "RefreshCurrentClimate", nil, {}))
end
"#,
        ),
        (
            r#""script.functions""#,
            r#"
function on_init()
    assert(not pcall(script.call, "SetInteractionDisabled", 0xA01, { 1 }))
end
"#,
        ),
    ] {
        let dir = tempdir().unwrap();
        let pkg = package(dir.path(), "int-one", perms, source);
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert!(!game.player_interaction_disabled(CLOSED));
    }
}
