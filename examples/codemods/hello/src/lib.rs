// SPDX-License-Identifier: MIT OR Apache-2.0

wit_bindgen::generate!({
    path: "../../../schemas/codemod/wit",
    world: "code-mod-with-lifecycle",
});

use nvforever::api::{script, storage};
use std::cell::Cell;

struct Hello;

thread_local! {
    static ADD_ID: Cell<Option<u32>> = const { Cell::new(None) };
    static INSTANCE_CALLS: Cell<u64> = const { Cell::new(0) };
}

impl Guest for Hello {
    fn init() -> Result<(), String> {
        use nvforever::api::{codemod, game_time, log, random};

        let id = codemod::self_id();
        let version = codemod::is_loaded(&id).unwrap_or_default();
        log::write(
            log::Level::Info,
            &format!(
                "Hello from {id} {version} (API {}, frame {}, hour {}, roll {})",
                codemod::api_version(),
                game_time::frame(),
                game_time::game_hour(),
                random::next_u32(),
            ),
        );
        let params = ["a", "b"].map(|name| script::Param {
            name: name.into(),
            kind: script::ParamType::Int,
            optional: false,
        });
        let id = script::register("Hello_Add", &params, script::ParamType::Int)
            .map_err(|e| e.message)?;
        ADD_ID.set(Some(id));
        Ok(())
    }

    fn call_function(id: u32, args: Vec<Value>, _: script::CallCtx) -> Result<Value, String> {
        if ADD_ID.get() != Some(id) {
            return Err("unknown function ID".into());
        }
        let [Value::Int(a), Value::Int(b)] = args.as_slice() else {
            return Err("Hello_Add expects two integers".into());
        };
        let total = a.checked_add(*b).ok_or("integer overflow")?;
        use nvforever::api::log;
        let count = saved_calls()?
            .checked_add(1)
            .ok_or("call counter overflow")?;
        storage::set("calls", &count.to_le_bytes()).map_err(|e| e.message)?;
        let instance_calls = INSTANCE_CALLS.get().saturating_add(1);
        INSTANCE_CALLS.set(instance_calls);
        log::write(
            log::Level::Info,
            &format!("Hello_Add: saved calls {count}, instance calls {instance_calls}"),
        );
        Ok(Value::Int(total))
    }

    fn on_game_loaded() {
        use nvforever::api::log;
        match saved_calls() {
            Ok(count) => log::write(
                log::Level::Info,
                &format!("game-loaded: saved calls {count}"),
            ),
            Err(error) => log::write(log::Level::Warn, &error),
        }
    }

    fn on_tick() {}
    fn on_visual_tick(_: f32) {}
    fn on_config_changed(_: String) {}
    fn on_shutdown() {}
}

fn saved_calls() -> Result<u64, String> {
    match storage::get("calls") {
        Some(bytes) => bytes
            .try_into()
            .map(u64::from_le_bytes)
            .map_err(|_| "invalid saved call counter".into()),
        None => Ok(0),
    }
}

export!(Hello);
