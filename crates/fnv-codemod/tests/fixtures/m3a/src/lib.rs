// SPDX-License-Identifier: MIT OR Apache-2.0

wit_bindgen::generate!({
    path: "../../../../../schemas/codemod/wit",
    world: "code-mod-gameplay",
});

use nvforever::api::{actors, codemod, config, events, hooks, random, script, storage, types, ui};

struct Fixture;

const TARGET: u32 = 0x106;
const FORM: u32 = 0x104;
const HOOKS: [hooks::Hook; 6] = [
    hooks::Hook::Damage,
    hooks::Hook::HitChance,
    hooks::Hook::BarterPrice,
    hooks::Hook::XpReward,
    hooks::Hook::LootRoll,
    hooks::Hook::FallDamage,
];

fn record(byte: u8) {
    let mut log = storage::get("trace").unwrap_or_default();
    log.push(byte);
    storage::set("trace", &log).unwrap();
    ui::show_message(&format!("{}:{}", codemod::self_id(), char::from(byte))).unwrap();
}

fn probe_random(id: &str) {
    use wasip2::random::{insecure, insecure_seed, random as wasi_random};
    match id {
        "hook-native-u32" => {
            let _ = random::next_u32();
        }
        "hook-native-f32" => {
            let _ = random::next_f32();
        }
        "hook-wasi-u64" => {
            let _ = wasi_random::get_random_u64();
        }
        "hook-wasi-bytes" => {
            let _ = wasi_random::get_random_bytes(1);
        }
        "hook-wasi-insecure-u64" => {
            let _ = insecure::get_insecure_random_u64();
        }
        "hook-wasi-insecure-bytes" => {
            let _ = insecure::get_insecure_random_bytes(1);
        }
        "hook-wasi-seed" => {
            let _ = insecure_seed::insecure_seed();
        }
        _ => {}
    }
}

impl Guest for Fixture {
    fn init() -> Result<(), String> {
        let id = codemod::self_id();
        if id.starts_with("hook-") {
            for hook in HOOKS {
                hooks::register(hook).map_err(|e| e.message)?;
            }
            probe_random(&id);
        }
        if id.starts_with("event-") {
            for (kind, subject, form) in [
                (events::Kind::Hit, Some(TARGET), Some(FORM)),
                (events::Kind::Death, Some(TARGET), None),
                (events::Kind::Tick, None, None),
            ] {
                events::subscribe(events::Filter {
                    kind,
                    subject,
                    form,
                })
                .map_err(|e| e.message)?;
            }
        }
        if id.starts_with("box-") {
            let id = ui::show_message_box("Select", &["First".into(), "Second".into()])
                .map_err(|e| e.message)?;
            storage::set("box", &id.to_le_bytes()).map_err(|e| e.message)?;
            ui::show_message("Test message").map_err(|e| e.message)?;
            ui::set_float("globals()/x", 15.0).map_err(|e| e.message)?;
            assert_eq!(ui::get_float("globals()/x").unwrap(), 15.0);
            ui::set_text("globals()/string", "changed").map_err(|e| e.message)?;
        }
        if id.starts_with("reply-") {
            let box_id = ui::show_message_box(&id, &["OK".into()]).map_err(|e| e.message)?;
            storage::set("box", &box_id.to_le_bytes()).map_err(|e| e.message)?;
            if id == "reply-fail" {
                return Err("init failed after opening a box".into());
            }
            if id == "reply-fault" {
                ui::show_message_box("Second box", &["OK".into()]).map_err(|e| e.message)?;
            }
        }
        if id == "lifecycle-budget" {
            for kind in [
                events::Kind::GameLoaded,
                events::Kind::NewGame,
                events::Kind::BeforeSave,
                events::Kind::Tick,
            ] {
                events::subscribe(events::Filter {
                    kind,
                    subject: None,
                    form: None,
                })
                .map_err(|e| e.message)?;
            }
        }
        Ok(())
    }

    fn on_event(event: events::Event) {
        match event {
            events::Event::GameLoaded => record(b'L'),
            events::Event::NewGame => record(b'N'),
            events::Event::BeforeSave => record(b'S'),
            events::Event::Hit(_) => {
                record(b'H');
                if codemod::self_id() == "event-kill" {
                    actors::kill(TARGET, None).unwrap();
                    record(b'K');
                }
            }
            events::Event::Death(_) => record(b'D'),
            events::Event::Tick(_) => {
                assert_eq!(
                    hooks::register(hooks::Hook::Damage).unwrap_err().code,
                    types::ErrorCode::WrongStage
                );
                record(b'T');
            }
            events::Event::MessageBoxAnswer((id, button)) => {
                let mut answer = id.to_le_bytes().to_vec();
                answer.extend(button.to_le_bytes());
                storage::set("answer", &answer).unwrap();
            }
            _ => {}
        }
    }

    fn on_hook(hook: hooks::Hook, input: Vec<u8>) -> Vec<u8> {
        assert_eq!(
            actors::kill(TARGET, None).unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            script::call("Kill", Some(TARGET), &[]).unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            storage::set("forbidden", &[]).unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            storage::remove("forbidden").unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            ui::show_message("forbidden").unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            ui::show_message_box("forbidden", &["OK".into()])
                .unwrap_err()
                .code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            ui::set_float("a/b", 0.0).unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        assert_eq!(
            ui::set_text("a/b", "").unwrap_err().code,
            types::ErrorCode::WrongStage
        );
        let id = codemod::self_id();
        probe_random(&id);
        let value = f64::from_le_bytes(input[1..9].try_into().unwrap());
        let value = match id.as_str() {
            "hook-first" if hook == hooks::Hook::LootRoll => 0.0,
            "hook-first" => value + 2.0,
            "hook-trap" => panic!("intentional hook trap"),
            "hook-invalid" => f64::NAN,
            _ if hook == hooks::Hook::LootRoll => value,
            _ => value * 2.0,
        };
        let mut bytes = vec![1];
        bytes.extend(value.to_le_bytes());
        bytes
    }

    fn on_config_changed(key: String) {
        if key == "fault" && codemod::self_id() == "reply-fault" {
            panic!("intentional gameplay fault");
        }
        if key == "count" {
            storage::set("count", &config::get_int(&key).unwrap().to_le_bytes()).unwrap();
        }
    }
    fn on_visual_tick(_: f32) {}
    fn on_shutdown() {}
}

export!(Fixture);
