// SPDX-License-Identifier: MIT OR Apache-2.0
//! Unified Luau script host for NVForever Code Mods (`api = "0.1"` and `api = "0.2"`).
//!
//! Built with `mlua` (vendored Luau) targeting `wasm32-wasip2`. At load time it
//! queries `codemod.api-version()` and exposes `0.2`-only modules (`mod_scope`)
//! strictly when `api == "0.2"`.
use mlua::{Function, Lua, LuaOptions, MultiValue, RegistryKey, StdLib, Value as LuaValue};
use std::cell::RefCell;

mod api;
mod api_v02;
mod payload;

#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../nvforever-codemod/wit-v02",
        inline: r#"
        package nvforever:script-host;

        world sandbox {
            include nvforever:api/rust-sdk-v02@0.2.0;
            export prepare-scripts: func(files: list<tuple<string, list<u8>>>) -> result<_, string>;
        }
    "#,
        world: "sandbox",
        with: {
            "nvforever:api/types@0.1.0": nvforever_codemod::types,
            "nvforever:api/log@0.1.0": nvforever_codemod::log,
            "nvforever:api/game-time@0.1.0": nvforever_codemod::game_time,
            "nvforever:api/random@0.1.0": nvforever_codemod::random,
            "nvforever:api/codemod@0.1.0": nvforever_codemod::codemod,
            "nvforever:api/forms@0.1.0": nvforever_codemod::forms,
            "nvforever:api/refs@0.1.0": nvforever_codemod::refs,
            "nvforever:api/actors@0.1.0": nvforever_codemod::actors,
            "nvforever:api/inventory@0.1.0": nvforever_codemod::inventory,
            "nvforever:api/quests@0.1.0": nvforever_codemod::quests,
            "nvforever:api/globals@0.1.0": nvforever_codemod::globals,
            "nvforever:api/script@0.1.0": nvforever_codemod::script,
            "nvforever:api/storage@0.1.0": nvforever_codemod::storage,
            "nvforever:api/events@0.1.0": nvforever_codemod::events,
            "nvforever:api/hooks@0.1.0": nvforever_codemod::hooks,
            "nvforever:api/config@0.1.0": nvforever_codemod::config,
            "nvforever:api/ui@0.1.0": nvforever_codemod::ui,
            "nvforever:api/visual-bones@0.1.0": nvforever_codemod::visual_bones,
            "nvforever:api/nif-data@0.1.0": nvforever_codemod::nif_data,
            "nvforever:api/world-query@0.1.0": nvforever_codemod::world_query,
            "nvforever:api/modifier-types@0.2.0": nvforever_codemod::v02::modifier_types,
            "nvforever:api/mod-scope@0.2.0": nvforever_codemod::v02::mod_scope,
            "nvforever:api/weather-sky@0.2.0": nvforever_codemod::v02::weather_sky,
            "nvforever:api/vfx-render@0.2.0": nvforever_codemod::v02::vfx_render,
            "nvforever:api/audio-3d@0.2.0": nvforever_codemod::v02::audio_3d,
            "nvforever:api/physics-movement@0.2.0": nvforever_codemod::v02::physics_movement,
            "nvforever:api/input-camera@0.2.0": nvforever_codemod::v02::input_camera,
            "nvforever:api/animations@0.2.0": nvforever_codemod::v02::animations,
            "nvforever:api/spatial-query@0.2.0": nvforever_codemod::v02::spatial_query,
            "nvforever:api/events-v02@0.2.0": nvforever_codemod::v02::events_v02,
            "nvforever:api/hud-overlay@0.2.0": nvforever_codemod::v02::hud_overlay,
            "nvforever:api/combat-pipeline@0.2.0": nvforever_codemod::v02::combat_pipeline,
            "nvforever:api/content@0.2.0": nvforever_codemod::v02::content,
            "nvforever:api/ai-patrols@0.2.0": nvforever_codemod::v02::ai_patrols,
            "nvforever:api/dialogue-audio@0.2.0": nvforever_codemod::v02::dialogue_audio,
            "nvforever:api/quests-world@0.2.0": nvforever_codemod::v02::quests_world,
            "nvforever:api/rpg-economy@0.2.0": nvforever_codemod::v02::rpg_economy,
            "nvforever:api/status-effects@0.2.0": nvforever_codemod::v02::status_effects,
            "nvforever:api/vehicles@0.2.0": nvforever_codemod::v02::vehicles,
        },
    });
}

use bindings::{CallCtx, Event, Guest, Hook, Value};

/// Deterministic C `clock()` stub for Luau's `lmathlib.cpp` / `lperf.cpp` on `wasm32-wasip2`.
/// `os` and `math.randomseed` are removed from the Luau sandbox and `math.random` is routed
/// through the host's deterministic `random` import, so `clock()` never observes wall time.
#[cfg(target_os = "wasi")]
#[no_mangle]
pub extern "C" fn clock() -> i64 {
    0
}

struct ScriptHost {
    lua: Lua,
    chunks: Vec<(String, RegistryKey)>,
}

thread_local! {
    static HOST: RefCell<Option<ScriptHost>> = const { RefCell::new(None) };
}

impl ScriptHost {
    fn prepare(files: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        let lua = Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default())
            .map_err(|e| e.to_string())?;
        api::install(&lua).map_err(|e| e.to_string())?;
        if nvforever_codemod::codemod::api_version() == "0.2" {
            api_v02::install(&lua).map_err(|e| e.to_string())?;
        }
        // Freeze standard libraries and installed API tables before compiling/running
        // untrusted mod scripts. Top-level script globals stay writable in the
        // sandboxed global environment.
        lua.sandbox(true).map_err(|e| e.to_string())?;

        let mut chunks = Vec::with_capacity(files.len());
        for (name, bytes) in files {
            let func = lua
                .load(&bytes[..])
                .set_name(&name)
                .into_function()
                .map_err(|e| format!("{name}: {e}"))?;
            let key = lua.create_registry_value(func).map_err(|e| format!("{name}: {e}"))?;
            chunks.push((name, key));
        }
        Ok(Self { lua, chunks })
    }

    fn init(&mut self) -> Result<(), String> {
        for (name, key) in std::mem::take(&mut self.chunks) {
            let func: Function = self
                .lua
                .registry_value(&key)
                .map_err(|e| format!("{name}: {e}"))?;
            let _ = self.lua.remove_registry_value(key);
            func.call::<()>(()).map_err(|e| format!("{name}: {e}"))?;
        }
        self.callback("on_init", |_| Ok(MultiValue::new()), |_, _| Ok(()))
    }

    fn callback<R>(
        &mut self,
        name: &'static str,
        args: impl FnOnce(&Lua) -> mlua::Result<MultiValue>,
        result: impl FnOnce(&Lua, LuaValue) -> mlua::Result<R>,
    ) -> Result<R, String> {
        let value = match self.lua.globals().get::<LuaValue>(name).map_err(|e| e.to_string())? {
            LuaValue::Nil => LuaValue::Nil,
            LuaValue::Function(function) => {
                let args = args(&self.lua).map_err(|e| e.to_string())?;
                function.call::<LuaValue>(args).map_err(|e| e.to_string())?
            }
            _ => return Err(format!("{name} must be a function")),
        };
        result(&self.lua, value).map_err(|e| e.to_string())
    }
}

fn with_host<R>(f: impl FnOnce(&mut ScriptHost) -> Result<R, String>) -> Result<R, String> {
    HOST.with_borrow_mut(|host| f(host.as_mut().ok_or("scripts were not prepared")?))
}

fn log_error(result: Result<(), String>) {
    if let Err(error) = result {
        nvforever_codemod::log::write(nvforever_codemod::log::Level::Warn, &error);
    }
}

struct GuestHost;

impl Guest for GuestHost {
    fn prepare_scripts(files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let script_host = ScriptHost::prepare(files)?;
        HOST.set(Some(script_host));
        Ok(())
    }

    fn init() -> Result<(), String> {
        with_host(ScriptHost::init)
    }

    fn on_event(event: Event) {
        log_error(with_host(|host| {
            host.callback("on_event", |lua| payload::event(lua, event), |_, _| Ok(()))
        }));
    }

    fn on_event_v02(event: nvforever_codemod::v02::EventV02) {
        if nvforever_codemod::codemod::api_version() == "0.2" {
            log_error(with_host(|host| {
                host.callback(
                    "on_event_v02",
                    |lua| api_v02::event_v02_args(lua, event),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_pre_damage(
        event: nvforever_codemod::v02::PreDamageEvent,
    ) -> nvforever_codemod::v02::DamageDecision {
        let pass = nvforever_codemod::v02::DamageDecision {
            scale: 1.0,
            flat_delta: 0.0,
            cancel: false,
            reflect_to_attacker: 0.0,
        };
        if nvforever_codemod::codemod::api_version() != "0.2" {
            return pass;
        }
        match with_host(|host| api_v02::invoke_pre_damage(&host.lua, event)) {
            Ok(decision) => decision,
            Err(error) => {
                log_error(Err(error));
                pass
            }
        }
    }

    fn on_dialogue_choice(
        event: nvforever_codemod::v02::DialogueChoiceEvent,
    ) -> nvforever_codemod::v02::DialogueResponse {
        let close = nvforever_codemod::v02::DialogueResponse {
            next_node_id: String::new(),
            text: String::new(),
            choices: Vec::new(),
            close: true,
            audio_asset: None,
            duration_secs: 0.0,
        };
        if nvforever_codemod::codemod::api_version() != "0.2" {
            return close;
        }
        match with_host(|host| api_v02::invoke_dialogue_choice(&host.lua, event)) {
            Ok(resp) => resp,
            Err(error) => {
                log_error(Err(error));
                close
            }
        }
    }

    fn call_function(id: u32, args: Vec<Value>, ctx: CallCtx) -> Result<Value, String> {
        with_host(|host| {
            host.callback(
                "on_call",
                |lua| payload::call(lua, id, args, ctx),
                payload::script_value,
            )
        })
    }

    fn on_hook(kind: Hook, input: Vec<u8>) -> Vec<u8> {
        match with_host(|host| {
            host.callback(
                "on_hook",
                |lua| payload::hook(lua, kind, &input),
                |_, value| {
                    if value.is_nil() {
                        return Ok(Vec::new());
                    }
                    let number = match value {
                        LuaValue::Number(n) => n,
                        LuaValue::Integer(n) => n as f64,
                        _ => return Err(mlua::Error::runtime("on_hook expects a number or nil")),
                    };
                    Ok(nvforever_codemod::HookOutput::with_value(kind, number)
                        .encode_for(kind)
                        .map_or_else(Vec::new, |bytes| bytes.to_vec()))
                },
            )
        }) {
            Ok(bytes) => bytes,
            Err(error) => {
                log_error(Err(error));
                Vec::new()
            }
        }
    }

    fn on_config_changed(key: String) {
        log_error(with_host(|host| {
            host.callback(
                "on_config_changed",
                |lua| Ok(MultiValue::from_iter([LuaValue::String(lua.create_string(&key)?)])),
                |_, _| Ok(()),
            )
        }));
    }

    fn on_visual_tick(_: f32) {}

    fn on_shutdown() {
        if nvforever_codemod::codemod::api_version() == "0.2" {
            log_error(with_host(|host| {
                host.callback("on_shutdown", |_| Ok(MultiValue::new()), |_, _| Ok(()))
            }));
        }
        HOST.set(None);
    }
}

bindings::export!(GuestHost with_types_in bindings);
