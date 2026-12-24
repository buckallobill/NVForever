//! `SetNextHolsterSpeed` from a Luau mod through `script.call`: the ask reaches the game
//! with `script.functions` and `game.write`, and is a Luau error without them or with a
//! bad speed.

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
name = "Holster {id}"
version = "0.3.0"
api = "{api}"
runtime = "luau"
scripts = ["mod.luau"]
authors = ["Test"]
license = "MIT"
description = "SetNextHolsterSpeed test"
permissions = [{perms}]
script-permissions = [{perms}]
function-prefix = "Hol_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

#[test]
fn a_luau_mod_asks_for_a_quicker_next_holster() {
    for api in ["0.3", "0.3.1"] {
        let dir = tempdir().unwrap();
        let pkg = package(
            dir.path(),
            &format!("holster-{}", api.replace('.', "")),
            api,
            r#""script.functions", "game.write""#,
            r#"
function on_init()
    script.call("SetNextHolsterSpeed", nil, { 2 })
    assert(not pcall(script.call, "SetNextHolsterSpeed", nil, { 0 }))
    assert(not pcall(script.call, "SetNextHolsterSpeed", nil, { "fast" }))
end
"#,
        );
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert_eq!(game.gaps.holster_speed_request, Some(2.0), "api {api}");
    }
}

#[test]
fn a_holster_speed_without_game_write_is_refused() {
    let dir = tempdir().unwrap();
    let pkg = package(
        dir.path(),
        "holster-denied",
        "0.3",
        r#""script.functions""#,
        r#"
function on_init()
    assert(not pcall(script.call, "SetNextHolsterSpeed", nil, { 2 }))
end
"#,
    );
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(game.gaps.holster_speed_request, None, "nothing was filed");
}

#[test]
fn a_luau_mod_holsters_the_players_weapon_on_a_guest_too() {
    for guest in [false, true] {
        let dir = tempdir().unwrap();
        let pkg = package(
            dir.path(),
            "holster-now",
            "0.3",
            r#""script.functions", "game.write""#,
            r#"
function on_init()
    script.call("SetNextHolsterSpeed", nil, { 2 })
    script.call("HolsterWeapon", 0x14, {})
end
"#,
        );
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        game.coop_guest = guest;
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert_eq!(game.gaps.holster_speed_request, Some(2.0), "guest: {guest}");
        assert_eq!(
            game.hud.weapon_asks,
            [(fnv_sim::FormId::PLAYER_REF, false)],
            "guest: {guest}"
        );
    }
}

#[test]
fn a_luau_mod_takes_the_players_weapon_out_on_a_guest_too() {
    for guest in [false, true] {
        let dir = tempdir().unwrap();
        let pkg = package(
            dir.path(),
            "weapon-out",
            "0.3",
            r#""script.functions", "game.write""#,
            r#"
function on_init()
    assert(not pcall(script.call, "SetWeaponOut", nil, { 1 }))
    script.call("SetWeaponOut", 0x14, { 1 })
end
"#,
        );
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        game.coop_guest = guest;
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert!(game.hud.forced_out.is_empty(), "guest: {guest}");
        assert!(game.take_draw_ask(), "guest: {guest}");
    }
}

#[test]
fn taking_the_weapon_out_without_game_write_is_refused() {
    let dir = tempdir().unwrap();
    let pkg = package(
        dir.path(),
        "weapon-out-denied",
        "0.3",
        r#""script.functions""#,
        r#"
function on_init()
    assert(not pcall(script.call, "SetWeaponOut", 0x14, { 1 }))
end
"#,
    );
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(!game.hud.draw_ask, "nothing was filed");
}
