// SPDX-License-Identifier: MIT OR Apache-2.0
//! `movement.*` (API 0.4, permission `anim.movement`): a movement claim and the
//! walk it can ask for. Nothing happens until a script calls one of these.
//!
//! Host errors return `nil, { code, message }`, as the other modules do.
use super::{multi_err, multi_ok_unit};
use mlua::{Error, Lua, LuaString, MultiValue, Result, UserData, Value};
use nvforever_codemod::v04::movement_control as native;

/// Opaque claim userdata. Scripts can only pass it back to `movement.*`.
#[derive(Clone, Copy)]
struct Claim(u64);

impl UserData for Claim {}

fn claim(value: &Value) -> Result<native::MovementClaim> {
    let wrong = || Error::runtime("expected a movement claim");
    match value {
        Value::UserData(ud) => ud
            .borrow::<Claim>()
            .map(|c| native::MovementClaim { token: c.0 })
            .map_err(|_| wrong()),
        _ => Err(wrong()),
    }
}

fn state_name(state: native::WalkState) -> &'static str {
    match state {
        native::WalkState::Idle => "idle",
        native::WalkState::Walking => "walking",
        native::WalkState::Arrived => "arrived",
        native::WalkState::Blocked => "blocked",
        native::WalkState::LetGo => "let-go",
    }
}

pub(crate) fn install(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "claim_movement",
        lua.create_function(|lua, (actor, mode): (u32, Option<LuaString>)| {
            let mode = match mode {
                Some(mode) => match mode.as_bytes().as_ref() {
                    b"engine-velocity" => native::RootMotionMode::EngineVelocity,
                    b"mod-displacement" => native::RootMotionMode::ModDisplacement,
                    _ => {
                        return Err(Error::runtime(
                            "mode must be \"engine-velocity\" or \"mod-displacement\"",
                        ))
                    }
                },
                None => native::RootMotionMode::EngineVelocity,
            };
            match native::claim_movement(actor, mode) {
                Ok(c) => Ok(MultiValue::from_iter([Value::UserData(
                    lua.create_userdata(Claim(c.token))?,
                )])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "release_movement",
        lua.create_function(|lua, c: Value| match native::release_movement(claim(&c)?) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lib.set(
        "walk_to",
        lua.create_function(|lua, (c, x, y, heading): (Value, f32, f32, Option<f32>)| {
            match native::walk_to(claim(&c)?, x, y, heading) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "get_walk_state",
        lua.create_function(|lua, c: Value| match native::get_walk_state(claim(&c)?) {
            Ok(state) => Ok(MultiValue::from_iter([Value::String(
                lua.create_string(state_name(state))?,
            )])),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lib.set(
        "stop_walk",
        lua.create_function(|lua, c: Value| match native::stop_walk(claim(&c)?) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lua.globals().set("movement", lib)?;
    Ok(())
}
