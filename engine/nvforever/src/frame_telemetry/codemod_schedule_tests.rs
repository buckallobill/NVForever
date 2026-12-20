use super::{finish_for_exit, FrameTelemetryPlugin};
use bevy::{diagnostic::FrameCount, prelude::*};
use fnv_install::EngineHome;
use fnv_save::SaveKind;
use nvf_play::{
    codemods::Launch,
    save::{read_for_load, SaveConfig, SavePlugin, SaveRequest},
    script::fixtures::insert_codemod_save_fixture,
};
use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::Arc};

const OWNED_HOME: &str = "NVF_CODEMOD_TELEMETRY_TEST_HOME";
const MOD_ID: &str = "telemetry-save";
const SAVE: &str = "telemetry-schedule";

#[test]
fn before_save_codemod_time_is_collected_on_the_save_frame() {
    // Isolate the real plugin's environment configuration and output paths.
    if let Some(home) = std::env::var_os(OWNED_HOME) {
        run_schedule(Path::new(&home));
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let (_, module) = module_path!().split_once("::").unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("{module}::before_save_codemod_time_is_collected_on_the_save_frame"),
        ])
        .env(OWNED_HOME, &home)
        .env("NVFOREVER_HOME", &home)
        .env("NVF_PLAY_TEST_FRAME_TELEMETRY", "60")
        .env("NVF_PLAY_TEST_FRAME_TELEMETRY_GPU", "0")
        .env_remove("NVF_PLAY_TEST_FRAME_TELEMETRY_RUN_ID")
        .env_remove("NVF_PLAY_TEST_FRAME_TELEMETRY_SCENARIO_ID")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "save schedule child failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // An invocation that selected no tests would also exit successfully.
    assert!(home.join("saves").join(format!("{SAVE}.nvfsave")).is_file());
}

fn run_schedule(home: &Path) {
    let data = home.parent().unwrap().join("staged-game/Data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("FalloutNV.esm"), []).unwrap();
    let home = EngineHome::new(home);
    fs::create_dir_all(home.saves()).unwrap();
    let guest = home.root.join("guest");
    fs::create_dir(&guest).unwrap();
    fs::write(
        guest.join("codemod.toml"),
        r#"id = "telemetry-save"
name = "Telemetry Save"
version = "0.1.0"
api = "0.1"
component = "mod.wasm"
authors = ["Fixture"]
license = "MIT"
description = "Records a marker only during BeforeSave."
permissions = ["events", "save"]
function-prefix = "TelemetrySave_"
"#,
    )
    .unwrap();
    let wasm = wat::parse_str(
        r#"
        (component
          (import "nvforever:api/types@0.1.0" (instance $types
            (type $code (enum "not-found" "wrong-type" "not-loaded" "invalid-arg" "denied" "wrong-stage" "failed"))
            (export "error-code" (type $error-code (eq $code)))
            (type $err (record (field "code" $error-code) (field "message" string)))
            (export "error" (type (eq $err)))))
          (alias export $types "error" (type $error))
          (import "nvforever:api/storage@0.1.0" (instance $storage
            (export "set" (func (param "key" string) (param "data" (list u8)) (result (result (error $error)))))))
          (import "nvforever:api/events@0.1.0" (instance $events
            (type $kind-t (enum
              "game-loaded" "new-game" "before-save" "cell-attached" "cell-detached"
              "load-3d" "unload-3d" "equip" "unequip" "item-added" "item-removed"
              "hit" "death" "activate" "combat-start" "combat-end" "quest-stage"
              "menu-open" "menu-close" "message-box-answer" "tick"))
            (export "kind" (type $kind (eq $kind-t)))
            (type $filter-t (record (field "kind" $kind) (field "subject" (option u32)) (field "form" (option u32))))
            (export "filter" (type $filter (eq $filter-t)))
            (export "subscribe" (func (param "f" $filter) (result (result (error $error)))))
            (type $equip-t (record (field "actor" u32) (field "item" u32)))
            (export "equip-info" (type $equip (eq $equip-t)))
            (type $item-t (record (field "holder" u32) (field "item" u32) (field "count" s32) (field "from" (option u32))))
            (export "item-info" (type $item (eq $item-t)))
            (type $hit-t (record
              (field "target" u32) (field "attacker" (option u32)) (field "weapon" (option u32))
              (field "projectile" (option u32)) (field "damage" f32) (field "body-part" (option string))
              (field "critical" bool) (field "sneak" bool)))
            (export "hit-info" (type $hit (eq $hit-t)))
            (type $death-t (record (field "actor" u32) (field "killer" (option u32))))
            (export "death-info" (type $death (eq $death-t)))
            (type $act-t (record (field "target" u32) (field "by" u32)))
            (export "activate-info" (type $act (eq $act-t)))
            (type $event-t (variant
              (case "game-loaded") (case "new-game") (case "before-save")
              (case "cell" (tuple $kind u32))
              (case "load-3d" u32) (case "unload-3d" u32)
              (case "equip" $equip) (case "unequip" $equip)
              (case "item" $item) (case "hit" $hit) (case "death" $death) (case "activate" $act)
              (case "combat" (tuple $kind u32 (option u32)))
              (case "quest-stage" (tuple u32 u16))
              (case "menu" (tuple $kind string))
              (case "message-box-answer" (tuple u32 u32))
              (case "tick" f32)))
            (export "event" (type (eq $event-t)))))
          (alias export $events "event" (type $event))
          (core module $mem
            (memory (export "memory") 1)
            (data (i32.const 16) "before-save")
            (data (i32.const 32) "ran")
            (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256))
          (core instance $abi (instantiate $mem))
          (alias core export $abi "memory" (core memory $memory))
          (alias core export $abi "realloc" (core func $realloc))
          (core func $subscribe (canon lower (func $events "subscribe") (memory $memory) (realloc $realloc)))
          (core func $set (canon lower (func $storage "set") (memory $memory) (realloc $realloc)))
          (core module $guest
            (import "abi" "memory" (memory 1))
            (import "abi" "subscribe" (func $subscribe (param i32 i32 i32 i32 i32 i32)))
            (import "abi" "set" (func $set (param i32 i32 i32 i32 i32)))
            (func (export "init") (result i32)
              i32.const 2 i32.const 0 i32.const 0 i32.const 0 i32.const 0 i32.const 64 call $subscribe
              i32.const 64 i32.load8_u if unreachable end
              i32.const 0)
            (func (export "shutdown"))
            (func (export "on_event")
              (param $tag i32) (param i32) (param i32) (param i32) (param i32) (param i32) (param i32)
              (param i32) (param f32) (param i32) (param i32) (param i32) (param i32) (param i32)
              local.get $tag i32.const 2 i32.ne if unreachable end
              i32.const 16 i32.const 11 i32.const 32 i32.const 3 i32.const 64 call $set
              i32.const 64 i32.load8_u if unreachable end))
          (core instance $host (export "memory" (memory $memory)) (export "subscribe" (func $subscribe)) (export "set" (func $set)))
          (core instance $instance (instantiate $guest (with "abi" (instance $host))))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $instance "init") (memory $memory)))
          (func (export "on-shutdown") (canon lift (core func $instance "shutdown")))
          (func (export "on-event") (param "e" $event)
            (canon lift (core func $instance "on_event") (memory $memory) (realloc $realloc))))
        "#,
    )
    .unwrap();
    fs::write(guest.join("mod.wasm"), wasm).unwrap();
    let launch = Launch::discover(
        Some(&home),
        Arc::new(fnv_vfs::Vfs::open(&data, &[]).unwrap()),
        &[],
        Some(&guest),
    )
    .unwrap();

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::log::LogPlugin::default(),
        FrameTelemetryPlugin(data),
        SavePlugin,
    ));
    let path = app.world().resource::<SaveConfig>().path_of(SAVE).unwrap();
    assert!(path.starts_with(home.saves()));
    insert_codemod_save_fixture(&mut app, &launch);
    app.update();
    let save_frame = app.world().resource::<FrameCount>().0;
    app.world_mut().write_message(SaveRequest {
        name: SAVE.into(),
        kind: SaveKind::Manual,
    });
    app.update();
    app.world_mut().write_message(AppExit::Success);
    app.update();
    finish_for_exit(app.world_mut());

    let (_, body, _) = read_for_load(&path, &[]).unwrap();
    assert_eq!(body.codemods[MOD_ID].storage["before-save"], b"ran");
    let capture_path = fs::read_dir(home.logs())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let capture = fs::read_to_string(capture_path).unwrap();
    let frames: Vec<Value> = capture
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["type"] == "frame")
        .collect();
    assert_eq!(frames.len(), 3, "{capture}");
    for (frame, expected) in frames.iter().zip(save_frame - 1..=save_frame + 1) {
        assert_eq!(frame["main_frame"], expected, "{frame}");
        if expected == save_frame {
            assert!(
                frame["codemod_ns"][MOD_ID]
                    .as_u64()
                    .is_some_and(|ns| ns > 0),
                "{frame}"
            );
        } else {
            assert_eq!(frame["codemod_ns"][MOD_ID], 0, "{frame}");
        }
    }
}
