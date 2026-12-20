use super::{
    gameplay_tests::WorldFixture,
    nvforever::api::{config, events, hooks, ui},
    tests::{fixture, host, MANIFEST},
    *,
};
use fnv_game::{
    code_mod::{Event, MAX_QUEUED_GAMEPLAY_EVENTS},
    combat::HitInfo,
    experience,
    vats::{VatsShot, VATS_ACTION_ATTACK},
};
use fnv_sim::FormId;
use std::{fs, path::Path};

const TARGET: FormId = FormId(0x106);
const ITEM: FormId = FormId(0x104);
const ALL_PERMISSIONS: &str =
    r#"["game.read", "game.write", "events", "hooks", "config", "ui", "save"]"#;
const SETTINGS: &str = r#"
[count]
type = "int"
default = 7
min = 0
max = 10
description = "A bounded number"

[ratio]
type = "float"
default = 1.25

[active]
type = "bool"
default = false

[label]
type = "text"
default = "original"
"#;

fn manifest(id: &str) -> String {
    format!(
        "{}
permissions = {ALL_PERMISSIONS}",
        MANIFEST.replace("hello", id)
    )
}

fn component(var: &str) -> Vec<u8> {
    fs::read(std::env::var_os(var).unwrap_or_else(|| panic!("build the component and set {var}")))
        .unwrap()
}

fn package(path: &Path, manifest: &str, settings: &str, bytes: &[u8]) -> Package {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("codemod.toml"), manifest).unwrap();
    let metadata = Manifest::parse(manifest).unwrap();
    fs::write(path.join(metadata.component), bytes).unwrap();
    fs::write(path.join("config.toml"), settings).unwrap();
    Package::open(path).unwrap()
}

#[test]
fn config_defaults_overrides_and_invalid_fallback() {
    let schema = crate::ConfigSchema::parse(SETTINGS).unwrap();
    let values = schema.values(
        "example",
        "[other]
count=2
[example]
count=11
ratio=nan
active=1
label=current",
    );
    assert_eq!(values["count"], crate::ConfigValue::Int(7));
    assert_eq!(values["ratio"], crate::ConfigValue::Float(1.25));
    assert_eq!(values["active"], crate::ConfigValue::Bool(true));
    assert_eq!(values["label"], crate::ConfigValue::Text("current".into()));
    assert!(crate::ConfigSchema::parse(
        "[x]
type='int'
default=1.5"
    )
    .is_err());
    assert!(crate::ConfigSchema::parse(
        "[x]
type='float'
default=1.0
min=2.0"
    )
    .is_err());
}

#[test]
fn extension_imports_refuse_missing_runtime_permissions() {
    let mut host = host();
    host.load(
        &Manifest::parse(MANIFEST).unwrap(),
        &fixture("", "", "", "", ""),
    )
    .unwrap();
    let data = host.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    let filter = events::Filter {
        kind: events::Kind::Tick,
        subject: None,
        form: None,
    };
    assert_eq!(
        events::Host::subscribe(data, filter).unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(
        hooks::Host::register(data, hooks::Hook::Damage)
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert!(config::Host::get_int(data, "count".into())
        .unwrap_err()
        .to_string()
        .contains("Denied"));
    let result = Bridge::without_game(ui::Host::show_message(data, "message".into())).unwrap();
    assert_eq!(result.unwrap_err().code, ErrorCode::Denied);
    data.permissions.insert("events".into());
    for subject in 0..256 {
        events::Host::subscribe(
            data,
            events::Filter {
                kind: events::Kind::Hit,
                subject: Some(subject),
                form: None,
            },
        )
        .unwrap();
    }
    let overflow = events::Filter {
        kind: events::Kind::Hit,
        subject: Some(256),
        form: None,
    };
    assert_eq!(
        events::Host::subscribe(data, overflow).unwrap_err().code,
        ErrorCode::InvalidArg
    );
}

#[test]
fn package_ui_xml_is_read_only_bounded_and_sorted() {
    let temp = tempfile::tempdir().unwrap();
    let package = package(temp.path(), &manifest("m3a"), SETTINGS, &[]);
    assert!(package.ui_xml().unwrap().is_empty());
    let ui = temp.path().join("ui");
    fs::create_dir(&ui).unwrap();
    fs::write(ui.join("b.xml"), "<rect/>").unwrap();
    fs::write(ui.join("a.xml"), "<menu/>").unwrap();
    fs::write(ui.join("other.txt"), "ignored").unwrap();
    let xml = package.ui_xml().unwrap();
    assert_eq!(
        (xml[0].name.as_str(), xml[0].text.as_str()),
        ("a.xml", "<menu/>")
    );
    assert_eq!(xml[1].name, "b.xml");
    fs::write(ui.join("b.xml"), vec![b'x'; 256 * 1024 + 1]).unwrap();
    assert!(package.ui_xml().is_err());
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn m3a_wasm_permissions_events_hooks_config_and_ui() {
    let wasm = component("NVF_M3A_COMPONENT");
    let temp = tempfile::tempdir().unwrap();
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let cache = CacheTrust::ephemeral(temp.path()).unwrap();
    let host = Arc::new(Mutex::new(
        Host::new(Some(cache), 777, Duration::ZERO).unwrap(),
    ));
    Host::attach_to_game(Arc::clone(&host), &mut game);

    let globals = game.ui_tree.globals();
    game.ui_tree.set_trait(globals, "x", Default::default());
    game.ui_tree.set_trait_str(globals, "string", "original");
    let mut guard = host.lock().unwrap();
    for permission in ["events", "hooks", "config", "ui"] {
        let denied = manifest("denied").replace(&format!(", \"{permission}\""), "");
        let result = guard
            .load(&Manifest::parse(&denied).unwrap(), &wasm)
            .unwrap_err();
        assert!(
            result
                .to_string()
                .contains(&format!("requires permission {permission}")),
            "{result:?}"
        );
    }
    for id in [
        "event-kill",
        "event-observer",
        "hook-first",
        "hook-trap",
        "hook-invalid",
        "hook-last",
        "box-first",
        "box-second",
        "config-probe",
    ] {
        let pkg = package(&temp.path().join(id), &manifest(id), SETTINGS, &wasm);
        guard
            .load_package_in_game(&pkg, temp.path(), None, &mut game)
            .unwrap_or_else(|err| panic!("{id}: {err:?}"));
    }
    drop(guard);

    let shot = VatsShot {
        weapon: ITEM,
        target: TARGET,
        distance: 1.0,
        condition: None,
        success: false,
        height: 0.0,
        action: VATS_ACTION_ATTACK,
    };
    let mut control = fixture.game();
    assert_eq!(
        control.vats_hit_chance(shot, 10.0, 95.0).to_bits(),
        10.0_f32.to_bits()
    );
    assert_eq!(
        control.barter_quote(TARGET, ITEM, true, 10.0).to_bits(),
        10.0_f64.to_bits()
    );
    assert_eq!(
        control.landing_damage(TARGET, 10.0).to_bits(),
        10.0_f64.to_bits()
    );
    assert_eq!(
        experience::award(&mut control, experience::Source::Script, 10.0),
        10.0
    );
    assert_eq!(game.vats_hit_chance(shot, 10.0, 95.0), 24.0);
    assert!(!host.lock().unwrap().gameplay_active("hook-trap"));
    assert_eq!(game.barter_quote(TARGET, ITEM, true, 10.0), 24.0);
    assert_eq!(game.landing_damage(TARGET, 10.0), 24.0);
    assert_eq!(
        experience::award(&mut game, experience::Source::Script, 10.0),
        24.0
    );
    let mut hooked_loot = fixture.game();
    Host::attach_to_game(Arc::clone(&host), &mut hooked_loot);
    let mut vanilla_loot = fixture.game();
    let loot_delta = |game: &mut Game<'_>| {
        let before = game.world.item_count(TARGET, ITEM).unwrap();
        assert!(game.kill(TARGET, None));
        game.world.item_count(TARGET, ITEM).unwrap() - before
    };
    assert_eq!(loot_delta(&mut vanilla_loot), 1);
    assert_eq!(loot_delta(&mut hooked_loot), 0);

    assert_eq!(
        game.ui_tree.get_string("globals()/string").as_deref(),
        Some("changed")
    );
    assert!(game.events.iter().any(|ev| matches!(&ev.kind, fnv_game::trace::EventKind::MessageShown { text: Some(s), .. } if s == "Test message")));
    game.press_button(1).unwrap();
    game.run_code_mod_stage(None);
    let saved = host.lock().unwrap().snapshot();
    assert_eq!(
        saved["box-first"].storage["answer"],
        [1, 0, 0, 0, 1, 0, 0, 0]
    );
    assert!(!saved["box-second"].storage.contains_key("answer"));
    assert!(!saved["event-observer"].storage.contains_key("answer"));
    game.press_button(0).unwrap();
    game.run_code_mod_stage(None);
    let saved = host.lock().unwrap().snapshot();
    assert_eq!(
        saved["box-second"].storage["answer"],
        [2, 0, 0, 0, 0, 0, 0, 0]
    );

    // These VATS-independent hit notifications isolate the subscription tests
    // from combat health and immunity checks.
    let hit = fnv_game::code_mod::Hit {
        attacker: Some(FormId::PLAYER_REF),
        weapon: Some(ITEM),
        projectile: None,
        damage: 3.0,
        body_part: None,
        critical: false,
        sneak: false,
    };
    game.queue_code_mod_event(Event::Hit {
        target: FormId::PLAYER_REF,
        info: hit,
    });
    game.queue_code_mod_event(Event::Hit {
        target: TARGET,
        info: fnv_game::code_mod::Hit {
            weapon: None,
            ..hit
        },
    });
    game.queue_code_mod_event(Event::Hit {
        target: TARGET,
        info: hit,
    });
    game.run_code_mod_stage(Some(0.02));
    let saved = host.lock().unwrap().snapshot();
    assert_eq!(saved["event-kill"].storage["trace"], b"HKDT");
    assert_eq!(saved["event-observer"].storage["trace"], b"HDT");
    let ordered: Vec<_> = game
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            fnv_game::trace::EventKind::MessageShown {
                text: Some(text), ..
            } if text.starts_with("event-") => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ordered,
        [
            "event-kill:H",
            "event-kill:K",
            "event-observer:H",
            "event-kill:D",
            "event-observer:D",
            "event-kill:T",
            "event-observer:T"
        ]
    );

    let ini = temp.path().join("codemods.ini");
    fs::write(
        &ini,
        "[config-probe]
count=9
",
    )
    .unwrap();
    let mut guard = host.lock().unwrap();
    guard.reload_config(temp.path(), Some(&mut game));
    assert_eq!(
        guard.snapshot()["config-probe"].storage["count"],
        9i64.to_le_bytes()
    );
    fs::write(
        &ini,
        "[config-probe]
count=99
",
    )
    .unwrap();
    guard.reload_config(temp.path(), Some(&mut game));
    assert_eq!(
        guard.snapshot()["config-probe"].storage["count"],
        7i64.to_le_bytes()
    );
    // Dev replacement reopens the same anchored home settings and keeps the
    // module's storage available to the newly initialized guest.
    let path = temp.path().join("config-probe");
    let pkg = Package::open(&path).unwrap();
    fs::write(&ini, "[config-probe]\ncount=8\n").unwrap();
    guard.reload_in_game(&pkg, &mut game).unwrap();
    guard.config_changed_in_game("config-probe", "count", &mut game).unwrap();
    assert_eq!(guard.snapshot()["config-probe"].storage["count"], 8i64.to_le_bytes());
    fs::write(&ini, "[config-probe]\ncount=99\n").unwrap();
    assert_eq!(
        fs::read_to_string(ini).unwrap(),
        "[config-probe]
count=99
"
    );
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn failed_init_box_cannot_answer_for_the_next_package() {
    let wasm = component("NVF_M3A_COMPONENT");
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let host = Arc::new(Mutex::new(host()));
    Host::attach_to_game(Arc::clone(&host), &mut game);
    let mut guard = host.lock().unwrap();
    let failed = Manifest::parse(&manifest("reply-fail")).unwrap();
    let error = guard.load_in_game(&failed, &wasm, &mut game).unwrap_err();
    assert!(format!("{error:#}").contains("init failed after opening a box"));
    assert!(game.front_box().is_none());
    assert!(game.menu.is_none());
    assert!(guard.mods.is_empty());

    let next = Manifest::parse(&manifest("reply-next")).unwrap();
    guard.load_in_game(&next, &wasm, &mut game).unwrap();
    assert_eq!(
        guard.snapshot()["reply-next"].storage["box"],
        2u32.to_le_bytes()
    );
    drop(guard);
    game.press_button(0).unwrap();
    game.run_code_mod_stage(None);
    let saved = host.lock().unwrap().snapshot();
    assert_eq!(
        saved["reply-next"].storage["answer"],
        [2, 0, 0, 0, 0, 0, 0, 0]
    );
    assert!(game.front_box().is_none());
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn gameplay_fault_purges_pending_boxes_and_replies_before_reload() {
    assert_fault_purges_boxes_and_replies(true);
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn config_fault_without_game_purges_pending_boxes_and_replies_on_reload() {
    assert_fault_purges_boxes_and_replies(false);
}

fn assert_fault_purges_boxes_and_replies(in_game: bool) {
    let wasm = component("NVF_M3A_COMPONENT");
    let dir = tempfile::tempdir().unwrap();
    let package = package(dir.path(), &manifest("reply-fault"), SETTINGS, &wasm);
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let host = Arc::new(Mutex::new(host()));
    Host::attach_to_game(Arc::clone(&host), &mut game);
    {
        let mut runtime = host.lock().unwrap();
        runtime
            .load_package_in_game(&package, dir.path(), None, &mut game)
            .unwrap();
    }
    game.press_button(0).unwrap();
    assert!(game.front_box().is_some(), "a second box is still pending");
    {
        let mut runtime = host.lock().unwrap();
        if in_game {
            runtime
                .config_changed_in_game("reply-fault", "fault", &mut game)
                .unwrap_err();
            assert!(game.front_box().is_none());
            assert!(game.menu.is_none());
            assert!(!std::iter::from_fn(|| game.next_code_mod_event())
                .any(|event| matches!(event, Event::BoxAnswer { .. })));
        } else {
            runtime.config_changed("reply-fault", "fault").unwrap_err();
            assert!(game.front_box().is_some(), "the fault ran without the game");
        }
        assert!(!runtime.gameplay_active("reply-fault"));
        runtime.reload_in_game(&package, &mut game).unwrap();
        assert!(!std::iter::from_fn(|| game.next_code_mod_event())
            .any(|event| matches!(event, Event::BoxAnswer { .. })));
        assert_eq!(runtime.snapshot()["reply-fault"].storage["box"], 3u32.to_le_bytes());
    }
    game.run_code_mod_stage(None);
    assert!(!host.lock().unwrap().snapshot()["reply-fault"].storage.contains_key("answer"));
    game.press_button(0).unwrap();
    game.run_code_mod_stage(None);
    assert_eq!(
        host.lock().unwrap().snapshot()["reply-fault"].storage["answer"],
        [3, 0, 0, 0, 0, 0, 0, 0]
    );
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn hooks_refuse_all_native_and_wasi_random_imports() {
    let wasm = component("NVF_M3A_COMPONENT");
    let mut host = host();
    for id in [
        "hook-native-u32",
        "hook-native-f32",
        "hook-wasi-u64",
        "hook-wasi-bytes",
        "hook-wasi-insecure-u64",
        "hook-wasi-insecure-bytes",
        "hook-wasi-seed",
    ] {
        let index = host.mods.len();
        // The guest uses the same import successfully from init.
        host.load(&Manifest::parse(&manifest(id)).unwrap(), &wasm)
            .unwrap();
        let before = host.snapshot()[id].rng.clone();
        let error = host
            .run_gameplay(
                index,
                None,
                GuestCall::Hook(hooks::Hook::Damage, vec![1; 21]),
            )
            .err()
            .expect("the random import should trap in a hook");
        let message = format!("{error:#}");
        assert!(message.contains("WrongStage"), "{id}: {message}");
        assert!(
            message.contains("random imports cannot run in a hook"),
            "{id}: {message}"
        );
        assert_eq!(host.snapshot()[id].rng, before);
    }
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn saturated_gameplay_queue_delivers_before_save_and_box_reply() {
    let wasm = component("NVF_M3A_COMPONENT");
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let host = Arc::new(Mutex::new(host()));
    Host::attach_to_game(Arc::clone(&host), &mut game);
    let mut guard = host.lock().unwrap();
    for id in ["lifecycle-budget", "reply-budget"] {
        guard
            .load_in_game(&Manifest::parse(&manifest(id)).unwrap(), &wasm, &mut game)
            .unwrap();
    }
    drop(guard);
    for _ in 0..MAX_QUEUED_GAMEPLAY_EVENTS + 10 {
        game.queue_code_mod_event(Event::Cell {
            cell: TARGET,
            attached: true,
        });
    }
    game.set_front_box_button(0).unwrap();
    game.queue_code_mod_event(Event::GameLoaded);
    game.queue_code_mod_event(Event::NewGame);
    game.code_mod_before_save();
    let mut body = fnv_save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new());
    let mut header = fnv_save::SaveHeader::new(fnv_save::SaveKind::Quick);
    host.lock().unwrap().write_save(&mut header, &mut body);
    let saved = body.codemods;
    assert_eq!(saved["lifecycle-budget"].storage["trace"], b"LNS");
    assert_eq!(
        saved["reply-budget"].storage["answer"],
        [1, 0, 0, 0, 0, 0, 0, 0]
    );
    assert!(game.next_code_mod_event().is_none());
    for _ in 0..MAX_QUEUED_GAMEPLAY_EVENTS {
        game.queue_code_mod_event(Event::Cell {
            cell: TARGET,
            attached: false,
        });
    }
    game.run_code_mod_stage(Some(0.02));
    assert_eq!(
        host.lock().unwrap().snapshot()["lifecycle-budget"].storage["trace"],
        b"LNST"
    );
}

#[test]
#[ignore = "run after building the bounty Wasm example"]
fn bounty_component_smoke_and_determinism() {
    let wasm = component("NVF_BOUNTY_COMPONENT");
    let temp = tempfile::tempdir().unwrap();
    let pkg = package(
        &temp.path().join("bounty"),
        include_str!("../../../../examples/codemods/bounty/codemod.toml"),
        include_str!("../../../../examples/codemods/bounty/config.toml"),
        &wasm,
    );
    fs::write(
        temp.path().join("codemods.ini"),
        "[bounty]
damage_multiplier=2
cap_threshold=10
",
    )
    .unwrap();
    let fixture = WorldFixture::combat();
    let scenario = || {
        let mut game = fixture.game();
        let host = Arc::new(Mutex::new(host()));
        Host::attach_to_game(Arc::clone(&host), &mut game);
        host.lock()
            .unwrap()
            .load_package_in_game(&pkg, temp.path(), None, &mut game)
            .unwrap();
        let info = HitInfo {
            attacker: Some(FormId::PLAYER_REF),
            ..Default::default()
        };
        let hit = game.hit(TARGET, 8.0, info);
        game.run_code_mod_stage(Some(0.02));
        let caps = game.world.item_count(FormId::PLAYER_REF, ITEM).unwrap();
        let trace = serde_json::to_vec(&game.events).unwrap();
        let mut body = fnv_save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new());
        let mut header = fnv_save::SaveHeader::new(fnv_save::SaveKind::Quick);
        header.saved_unix = 0;
        host.lock().unwrap().write_save(&mut header, &mut body);
        let save = fnv_save::encode(&header, &[], &serde_json::to_vec(&body).unwrap());
        (hit.dealt.to_bits(), caps, trace, save)
    };
    let first = scenario();
    assert_eq!(first.0, 16.0_f64.to_bits());
    assert_eq!(first.1, 1);
    assert_eq!(first, scenario());
}
