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
mod api_v03;
mod api_v031;
mod api_v04;
mod payload;

fn lua_integer_to_i32(value: mlua::Integer) -> Result<i32, std::num::TryFromIntError> {
    // Widen exactly first so the checked conversion works for either Lua integer width.
    i32::try_from(i128::from(value))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the canonical ABI flattens WIT records"
)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../nvforever-codemod/wit-v04",
        inline: r#"
        package nvforever:script-host;

        world sandbox {
            import discard-failed-callback: func();
            include nvforever:api/rust-sdk-v04@0.4.0;
            import callback-failed: func();
            import discard-callback-pivots: func(count: u32);
            import camera-allowed: func() -> bool;
            export prepare-scripts: func(files: list<tuple<string, list<u8>>>) -> result<_, string>;
            export eval-repl: func(source: string) -> result<string, string>;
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
            "nvforever:api/coop-net@0.3.0": nvforever_codemod::v03::coop_net,
            "nvforever:api/world-builder@0.3.0": nvforever_codemod::v03::world_builder,
            "nvforever:api/render-fx@0.3.0": nvforever_codemod::v03::render_fx,
            "nvforever:api/mod-interop@0.3.0": nvforever_codemod::v03::mod_interop,
            "nvforever:api/anim-ik@0.3.0": nvforever_codemod::v03::anim_ik,
            "nvforever:api/ui-menus@0.3.0": nvforever_codemod::v03::ui_menus,
            "nvforever:api/world-sim@0.3.0": nvforever_codemod::v03::world_sim,
            "nvforever:api/events-v03@0.3.0": nvforever_codemod::v03::events_v03,
            "nvforever:api/pad-input@0.3.0": nvforever_codemod::v03::pad_input,
            "nvforever:api/player-facing@0.3.0": nvforever_codemod::v03::player_facing,
            "nvforever:api/visual-share@0.3.0": nvforever_codemod::v03::visual_share,
            "nvforever:api/input-camera-ext@0.3.1": nvforever_codemod::v031::input_camera_ext,
            "nvforever:api/assets@0.3.1": nvforever_codemod::v031::assets,
            "nvforever:api/world-builder-ext@0.3.1": nvforever_codemod::v031::world_builder_ext,
            "nvforever:api/anim-ik-ext@0.3.1": nvforever_codemod::v031::anim_ik_ext,
            "nvforever:api/events-v031@0.3.1": nvforever_codemod::v031::events_v031,
            "nvforever:api/audio-3d-ext@0.3.1": nvforever_codemod::v031::audio_3d_ext,
            "nvforever:api/spatial-query-ext@0.3.1": nvforever_codemod::v031::spatial_query_ext,
            "nvforever:api/game-controls@0.3.1": nvforever_codemod::v031::game_controls,
            "nvforever:api/player-melee@0.3.1": nvforever_codemod::v031::player_melee,
            "nvforever:api/viewmodel@0.3.1": nvforever_codemod::v031::viewmodel,
            "nvforever:api/ai-pursuit@0.3.1": nvforever_codemod::v031::ai_pursuit,
            "nvforever:api/player-barrier@0.3.1": nvforever_codemod::v031::player_barrier,
            "nvforever:api/player-weapons@0.3.1": nvforever_codemod::v031::player_weapons,
            "nvforever:api/world-sim-ext@0.3.1": nvforever_codemod::v031::world_sim_ext,
            "nvforever:api/actor-query@0.3.1": nvforever_codemod::v031::actor_query,
            "nvforever:api/render-ext@0.3.1": nvforever_codemod::v031::render_ext,
            "nvforever:api/audio-live@0.3.1": nvforever_codemod::v031::audio_live,
            "nvforever:api/vehicle-pivots@0.4.0": nvforever_codemod::v04::vehicle_pivots,
            "nvforever:api/motion-types@0.4.0": nvforever_codemod::v04::motion_types,
            "nvforever:api/pose-control@0.4.0": nvforever_codemod::v04::pose_control,
            "nvforever:api/movement-control@0.4.0": nvforever_codemod::v04::movement_control,
            "nvforever:api/anim-assets@0.4.0": nvforever_codemod::v04::anim_assets,
            "nvforever:api/motion-kernels@0.4.0": nvforever_codemod::v04::motion_kernels,
            "nvforever:api/anim-events@0.4.0": nvforever_codemod::v04::anim_events,
            "nvforever:api/physical-rig@0.4.0": nvforever_codemod::v04::physical_rig,
            "nvforever:api/motion-debug@0.4.0": nvforever_codemod::v04::motion_debug,
            "nvforever:api/crosshair@0.4.0": nvforever_codemod::v04::crosshair,
            "nvforever:api/dust@0.4.0": nvforever_codemod::v04::dust,
            "nvforever:api/radio-audio@0.4.0": nvforever_codemod::v04::radio_audio,
            "nvforever:api/vehicle-shot-boxes@0.4.0": nvforever_codemod::v04::vehicle_shot_boxes,
            "nvforever:api/vehicle-motion@0.4.0": nvforever_codemod::v04::vehicle_motion,
            "nvforever:api/combat-vats@0.4.0": nvforever_codemod::v04::combat_vats,
            "nvforever:api/camera-cinematic@0.4.0": nvforever_codemod::v04::camera_cinematic,
            "nvforever:api/world-destruct@0.4.0": nvforever_codemod::v04::world_destruct,
            "nvforever:api/procedural-gfx@0.4.0": nvforever_codemod::v04::procedural_gfx,
            "nvforever:api/external-bridge@0.4.0": nvforever_codemod::v04::external_bridge,
            "nvforever:api/world-builder-v04@0.4.0": nvforever_codemod::v04::world_builder_v04,
            "nvforever:api/vfx-render-v04@0.4.0": nvforever_codemod::v04::vfx_render_v04,
            "nvforever:api/anim-ik-v04@0.4.0": nvforever_codemod::v04::anim_ik_v04,
            "nvforever:api/dialogue-v04@0.4.0": nvforever_codemod::v04::dialogue_v04,
            "nvforever:api/forms-v04@0.4.0": nvforever_codemod::v04::forms_v04,
            "nvforever:api/content-v04@0.4.0": nvforever_codemod::v04::content_v04,
            "nvforever:api/coop-revive-v04@0.4.0": nvforever_codemod::v04::coop_revive_v04,
            "nvforever:api/second-action-v04@0.4.0": nvforever_codemod::v04::second_action_v04,
            "nvforever:api/world-read-v04@0.4.0": nvforever_codemod::v04::world_read_v04,
            "nvforever:api/lang-v04@0.4.0": nvforever_codemod::v04::lang_v04,
            "nvforever:api/split-premades-v04@0.4.0": nvforever_codemod::v04::split_premades_v04,
            "nvforever:api/actor-control-v04@0.4.0": nvforever_codemod::v04::actor_control_v04,
            "nvforever:api/container-rules@0.4.0": nvforever_codemod::v04::container_rules,
            "nvforever:api/screen-v04@0.4.0": nvforever_codemod::v04::screen_v04,
            "nvforever:api/water@0.4.0": nvforever_codemod::v04::water,
            "nvforever:api/coop-players@0.4.0": nvforever_codemod::v04::coop_players,
            "nvforever:api/light-input@0.4.0": nvforever_codemod::v04::light_input,
            "nvforever:api/events-v04@0.4.0": nvforever_codemod::v04::events_v04,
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

impl Drop for ScriptHost {
    fn drop(&mut self) {
        api_v031::clear_ticket_caches(Some(&self.lua));
    }
}

thread_local! {
    static HOST: RefCell<Option<ScriptHost>> = const { RefCell::new(None) };
    // Only successful set-pivot-target calls queue commands. Several audio callbacks
    // can share one transaction, so report only the failed callback's count.
    static CALLBACK_PIVOTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The manifest's API version as a comparable `(major, minor, patch)` tuple, so a
/// check is "this version or newer" rather than a list a newer version falls
/// through (#8471). Spellings include `0.3.1`, `0.4` and `0.4.1`.
fn api_version_tuple() -> (u32, u32, u32) {
    let v = nvforever_codemod::codemod::api_version();
    let mut parts = v.split('.');
    // A part that does not parse falls to 0; the manifest only admits API_VERSIONS, so
    // this is a safety net, not a path a real manifest reaches (#8471 review).
    let major = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn is_v02_or_newer() -> bool {
    api_version_tuple() >= (0, 2, 0)
}

fn is_v03_or_newer() -> bool {
    api_version_tuple() >= (0, 3, 0)
}

fn is_v031_or_newer() -> bool {
    api_version_tuple() >= (0, 3, 1)
}

fn is_v04() -> bool {
    api_version_tuple() >= (0, 4, 0)
}

fn supports_dust() -> bool {
    api_version_tuple() >= (0, 4, 0)
}

impl ScriptHost {
    fn prepare(files: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        let lua = Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default())
            .map_err(|e| e.to_string())?;
        api::install(&lua).map_err(|e| e.to_string())?;
        if is_v02_or_newer() {
            api_v02::install(&lua).map_err(|e| e.to_string())?;
        }
        if is_v03_or_newer() {
            api_v03::install(&lua).map_err(|e| e.to_string())?;
        }
        if is_v031_or_newer() {
            api_v031::install(&lua).map_err(|e| e.to_string())?;
        }
        if is_v04() {
            api_v04::install(&lua).map_err(|e| e.to_string())?;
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
    CALLBACK_PIVOTS.set(0);
    let result =
        HOST.with_borrow_mut(|host| f(host.as_mut().ok_or("scripts were not prepared")?));
    let pivots = CALLBACK_PIVOTS.replace(0);
    // Event errors are logged and recovered, so the outer transaction can still commit.
    // Count the callback's pivots before a full rollback can remove them.
    if result.is_err() && pivots != 0 {
        bindings::discard_callback_pivots(pivots);
    }
    if result.is_err() && is_v04() {
        nvforever_codemod::v04::radio_audio::discard_sources();
        nvforever_codemod::v04::crosshair::discard_prompt();
    }
    if result.is_err() && supports_dust() {
        nvforever_codemod::v04::dust::discard_dust();
    }
    if result.is_err() {
        bindings::discard_failed_callback();
    }
    result
}

fn log_error(result: Result<(), String>) {
    if let Err(error) = result {
        bindings::callback_failed();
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

    fn on_vehicle_hit(hit: nvforever_codemod::v02::VehicleHitInfo) {
        if is_v02_or_newer() {
            log_error(with_host(|host| {
                host.callback(
                    "on_event_v02",
                    |lua| api_v02::vehicle_hit_args(lua, hit),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_event_v02(event: nvforever_codemod::v02::EventV02) {
        if is_v02_or_newer() {
            log_error(with_host(|host| {
                host.callback(
                    "on_event_v02",
                    |lua| api_v02::event_v02_args(lua, event),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_event_v03(event: nvforever_codemod::v03::EventV03) {
        if is_v03_or_newer() {
            log_error(with_host(|host| {
                host.callback(
                    "on_event_v03",
                    |lua| api_v03::event_v03_args(lua, event),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_pipboy_input(action: String) {
        if is_v031_or_newer() {
            log_error(with_host(|host| {
                host.callback("on_event", |lua| {
                    let data = lua.create_table()?;
                    data.set("action", action)?;
                    Ok(mlua::MultiValue::from_vec(vec![
                        mlua::Value::String(lua.create_string("pipboy-input")?),
                        mlua::Value::Table(data),
                    ]))
                }, |_, _| Ok(()))
            }));
        }
    }

    fn on_event_v031(event: nvforever_codemod::v031::ExtensionEvent) {
        if is_v031_or_newer() {
            log_error(with_host(|host| {
                host.callback(
                    "on_event_v031",
                    |lua| api_v031::event_v031_args(lua, event),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_interop_call(
        caller_mod_id: String,
        fn_name: String,
        payload: Vec<u8>,
    ) -> Result<Vec<u8>, nvforever_codemod::types::Error> {
        if !is_v03_or_newer() {
            return Err(nvforever_codemod::types::Error {
                code: nvforever_codemod::types::ErrorCode::Denied,
                message: "on_interop_call requires api >= \"0.3\"".into(),
            });
        }
        match with_host(|host| {
            api_v03::invoke_interop_call(&host.lua, &caller_mod_id, &fn_name, &payload)
        }) {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(err)) => Err(err),
            Err(msg) => Err(nvforever_codemod::types::Error {
                code: nvforever_codemod::types::ErrorCode::Failed,
                message: msg,
            }),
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
        if !is_v02_or_newer() {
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
        if !is_v02_or_newer() {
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

    fn on_sounds_start(
        items: Vec<nvforever_codemod::v031::SoundStartItem>,
    ) -> Vec<nvforever_codemod::v031::AudioDecision> {
        if !is_v031_or_newer() || items.is_empty() {
            return items.into_iter().map(|i| i.built_in).collect();
        }
        let defaults: Vec<_> = items.iter().map(|i| i.built_in).collect();
        match with_host(|host| api_v031::invoke_on_sounds_start(&host.lua, &items)) {
            Ok(decisions) => decisions,
            Err(error) => {
                log_error(Err(error));
                defaults
            }
        }
    }

    fn on_audio_tick(dt: f32) {
        if is_v031_or_newer() {
            log_error(with_host(|host| {
                host.callback(
                    "on_audio_tick",
                    |_| Ok(MultiValue::from_iter([LuaValue::Number(f64::from(dt))])),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_sounds_stop(ids: Vec<nvforever_codemod::v031::SoundId>) {
        if is_v031_or_newer() && !ids.is_empty() {
            log_error(with_host(|host| {
                host.callback(
                    "on_sounds_stop",
                    |lua| {
                        let t = lua.create_table()?;
                        for (i, id) in ids.iter().enumerate() {
                            t.set(i + 1, *id as f64)?;
                        }
                        Ok(MultiValue::from_iter([LuaValue::Table(t)]))
                    },
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_shutdown() {
        if is_v02_or_newer() {
            log_error(with_host(|host| {
                host.callback("on_shutdown", |_| Ok(MultiValue::new()), |_, _| Ok(()))
            }));
        }
        HOST.set(None);
    }

    fn on_motion_prepare(
        _dt: f32,
        _frames: Vec<nvforever_codemod::v04::ActorFrameIn>,
    ) -> Vec<nvforever_codemod::v04::MotionOut> {
        Vec::new()
    }

    fn on_pose_finalize(
        _dt: f32,
        _posts: Vec<nvforever_codemod::v04::ActorPost>,
    ) -> Vec<nvforever_codemod::v04::PoseOut> {
        Vec::new()
    }

    fn on_event_v04(e: nvforever_codemod::v04::EventV04) {
        if is_v04() {
            log_error(with_host(|host| {
                host.callback(
                    "on_event_v04",
                    move |lua| {
                        let t = api_v04::event_v04_to_lua(lua, e)?;
                        Ok(MultiValue::from_iter([LuaValue::Table(t)]))
                    },
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_second_action(target: u32) {
        if is_v04() {
            log_error(with_host(|host| {
                host.callback(
                    "on_second_action",
                    move |_| Ok(MultiValue::from_iter([LuaValue::Number(f64::from(target))])),
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn on_coop_revive_event(e: nvforever_codemod::v04::CoopReviveEvent) {
        if is_v04() {
            log_error(with_host(|host| {
                host.callback(
                    "on_coop_revive_event",
                    move |lua| {
                        let t = api_v04::coop_revive_event_to_lua(lua, e)?;
                        Ok(MultiValue::from_iter([LuaValue::Table(t)]))
                    },
                    |_, _| Ok(()),
                )
            }));
        }
    }

    fn eval_repl(source: String) -> Result<String, String> {
        HOST.with_borrow_mut(|slot| {
            if slot.is_none() {
                *slot = Some(ScriptHost::prepare(Vec::new())?);
            }
            let host = slot.as_mut().expect("repl host initialized");
            let trimmed = source.trim();
            let expr_src = format!("return ({trimmed})");
            let func = match host.lua.load(&expr_src).set_name("repl").into_function() {
                Ok(f) => f,
                Err(_) => host
                    .lua
                    .load(trimmed)
                    .set_name("repl")
                    .into_function()
                    .map_err(|e| e.to_string())?,
            };
            // Bounded Luau VM interrupt so infinite loops unwind cleanly inside the
            // guest without trapping Wasmtime or retiring a live targeted mod.
            const REPL_MAX_INTERRUPTS: u32 = 1_000;
            let ticks = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            let ticks_cb = std::sync::Arc::clone(&ticks);
            host.lua.set_interrupt(move |_| {
                if ticks_cb.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    >= REPL_MAX_INTERRUPTS
                {
                    return Err(mlua::Error::RuntimeError(
                        "REPL execution limit exceeded".into(),
                    ));
                }
                Ok(mlua::VmState::Continue)
            });
            let call_res: mlua::Result<MultiValue> = func.call(());
            host.lua.remove_interrupt();
            let values = call_res.map_err(|e| e.to_string())?;
            if values.is_empty() {
                return Ok("nil".into());
            }
            let mut parts = Vec::with_capacity(values.len());
            for val in values {
                parts.push(format_lua_repl_value(&val));
            }
            Ok(truncate_repl_str(parts.join(", ")))
        })
    }
}

fn format_lua_repl_value(val: &LuaValue) -> String {
    match val {
        LuaValue::Nil => "nil".into(),
        LuaValue::Boolean(b) => b.to_string(),
        LuaValue::Integer(i) => i.to_string(),
        LuaValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{:.0}", n)
            } else {
                format!("{n}")
            }
        }
        LuaValue::String(s) => format!("{:?}", s.to_string_lossy()),
        LuaValue::Table(t) => {
            let mut items = Vec::new();
            for (i, pair) in t.clone().pairs::<LuaValue, LuaValue>().enumerate() {
                if i >= 16 {
                    items.push("...".into());
                    break;
                }
                if let Ok((k, v)) = pair {
                    let ks = match k {
                        LuaValue::String(s) => s.to_string_lossy().to_string(),
                        LuaValue::Integer(n) => n.to_string(),
                        other => format!("{other:?}"),
                    };
                    let vs = match v {
                        LuaValue::Table(_) => "{...}".into(),
                        other => format_lua_repl_value(&other),
                    };
                    items.push(format!("{ks}={vs}"));
                }
            }
            format!("{{{}}}", items.join(", "))
        }
        LuaValue::Function(_) => "<function>".into(),
        other => format!("{other:?}"),
    }
}

fn truncate_repl_str(mut s: String) -> String {
    const MAX: usize = 4096;
    if s.len() <= MAX {
        return s;
    }
    let suffix = "... [truncated]";
    let mut end = MAX.saturating_sub(suffix.len()).min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s.push_str(suffix);
    s
}

bindings::export!(GuestHost with_types_in bindings);

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn wide_integer_signed_fields_check_both_limits() {
    let lua = Lua::new();
    let fields = lua.create_table().unwrap();
    let min = i64::from(i32::MIN);
    let max = i64::from(i32::MAX);
    for n in [min - 1, max + 1] {
        let value = LuaValue::Integer(n);
        fields.set("priority", value.clone()).unwrap();
        assert!(api_v02::opt_i32(&fields, "priority").is_err(), "accepted {n}");
        assert!(api_v03::checked_i32(&value, "priority").is_err(), "accepted {n}");
    }
    for n in [i32::MIN, i32::MAX] {
        let value = LuaValue::Integer(i64::from(n));
        fields.set("priority", value.clone()).unwrap();
        assert_eq!(api_v02::opt_i32(&fields, "priority").unwrap(), Some(n));
        assert_eq!(api_v03::checked_i32(&value, "priority").unwrap(), n);
    }
}
