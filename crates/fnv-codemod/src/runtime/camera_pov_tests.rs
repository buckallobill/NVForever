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
    for api in ["0.3", "0.3.1"] {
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
        assert_eq!(game.gaps.view_request, Some(false), "api {api}: the last ask was third person");
    }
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
