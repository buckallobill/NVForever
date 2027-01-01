// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::payload;
use mlua::{BorrowedStr, Error, Lua, LuaString, Result, Table, Value};
use nvforever_codemod::{
    actors, config, events, globals, hooks, inventory, log, quests, random, refs, script, storage,
    types, ui,
};

pub(crate) fn host<T>(result: std::result::Result<T, types::Error>) -> Result<T> {
    result.map_err(|e| Error::runtime(format!("{:?}: {}", e.code, e.message)))
}

pub(crate) fn text(value: &LuaString) -> Result<BorrowedStr> {
    value.to_str()
}

fn container_rules(t: &Table) -> Result<nvforever_codemod::v04::container_rules::Rules> {
    use crate::api_v02::{opt_f32, opt_str, opt_u32};
    use nvforever_codemod::v04::container_rules::{ItemRule, Rules};

    let only = match t.get::<Option<Table>>("only")? {
        None => None,
        Some(rows) => {
            let len = rows.raw_len();
            if len > 64 {
                return Err(Error::runtime("at most 64 container items"));
            }
            for pair in rows.clone().pairs::<Value, Value>() {
                let index = inventory_number(pair?.0)? as usize;
                if index == 0 || index > len {
                    return Err(Error::runtime("expected a dense item list"));
                }
            }
            let mut only = Vec::with_capacity(len);
            for index in 1..=len {
                let row = rows.raw_get::<Table>(index)?;
                only.push(ItemRule {
                    item: opt_u32(&row, "item")?.ok_or_else(|| Error::runtime("missing item"))?,
                    most: opt_u32(&row, "most")?,
                    text: opt_str(&row, "text")?,
                });
            }
            Some(only)
        }
    };
    Ok(Rules {
        only,
        text: opt_str(t, "text")?,
        quest_text: opt_str(t, "quest_text")?,
        max_weight: opt_f32(t, "max_weight")?,
        weight_text: opt_str(t, "weight_text")?,
    })
}

fn inventory_number(value: Value) -> Result<u32> {
    match value {
        Value::Integer(n) => u32::try_from(n).map_err(Error::external),
        Value::Number(n) if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n) => {
            Ok(n as u32)
        }
        _ => Err(Error::runtime("expected unsigned integer")),
    }
}

fn next_u64() -> u64 {
    (u64::from(random::next_u32()) << 32) | u64::from(random::next_u32())
}

const MAX_SAFE_INT: f64 = 9_007_199_254_740_991.0;

fn deterministic_math_random(_: &Lua, (m, n): (Option<f64>, Option<f64>)) -> Result<f64> {
    match (m, n) {
        (None, None) => Ok(f64::from(random::next_f32())),
        (Some(high), None) => {
            if !high.is_finite() || high.fract() != 0.0 || high < 1.0 || high > MAX_SAFE_INT {
                return Err(Error::runtime(
                    "math.random: upper bound must be an exact integer in [1, 2^53 - 1]",
                ));
            }
            let bound = high as u64;
            let value = (next_u64() % bound) + 1;
            Ok(value as f64)
        }
        (Some(low), Some(high)) => {
            if !low.is_finite()
                || !high.is_finite()
                || low.fract() != 0.0
                || high.fract() != 0.0
                || low > high
            {
                return Err(Error::runtime(
                    "math.random: interval bounds must be finite integers with low <= high",
                ));
            }
            let diff = high - low;
            if !diff.is_finite() || diff < 0.0 || diff > MAX_SAFE_INT {
                return Err(Error::runtime("math.random: interval too large"));
            }
            let bound = (diff as u64)
                .checked_add(1)
                .ok_or_else(|| Error::runtime("math.random: interval too large"))?;
            let offset = next_u64() % bound;
            Ok(low + offset as f64)
        }
        (None, Some(_)) => Err(Error::runtime("math.random: invalid arguments")),
    }
}

pub fn install(lua: &Lua) -> Result<()> {
    let env = lua.globals();

    // Strip any wall-clock, host I/O, or non-deterministic globals before sandboxing.
    for forbidden in [
        "os",
        "io",
        "package",
        "require",
        "dofile",
        "loadfile",
        "debug",
        "tick",
        "collectgarbage",
        "gcinfo",
        "getfenv",
        "setfenv",
        "newproxy",
    ] {
        env.raw_set(forbidden, Value::Nil)?;
    }

    // Route math.random through the mod's deterministic host RNG and remove randomseed.
    if let Ok(math) = env.get::<Table>("math") {
        math.raw_set("random", lua.create_function(deterministic_math_random)?)?;
        math.raw_set("randomseed", Value::Nil)?;
    }

    let log_tbl = lua.create_table()?;
    log_tbl.set(
        "trace",
        lua.create_function(|_, msg: LuaString| {
            log::write(log::Level::Trace, &text(&msg)?);
            Ok(())
        })?,
    )?;
    log_tbl.set(
        "debug",
        lua.create_function(|_, msg: LuaString| {
            log::write(log::Level::Debug, &text(&msg)?);
            Ok(())
        })?,
    )?;
    log_tbl.set(
        "info",
        lua.create_function(|_, msg: LuaString| {
            log::write(log::Level::Info, &text(&msg)?);
            Ok(())
        })?,
    )?;
    log_tbl.set(
        "warn",
        lua.create_function(|_, msg: LuaString| {
            log::write(log::Level::Warn, &text(&msg)?);
            Ok(())
        })?,
    )?;
    log_tbl.set(
        "error",
        lua.create_function(|_, msg: LuaString| {
            log::write(log::Level::Error, &text(&msg)?);
            Ok(())
        })?,
    )?;
    env.set("log", log_tbl)?;

    let random_tbl = lua.create_table()?;
    random_tbl.set("next_u32", lua.create_function(|_, ()| Ok(random::next_u32()))?)?;
    random_tbl.set("next_f32", lua.create_function(|_, ()| Ok(random::next_f32()))?)?;
    env.set("random", random_tbl)?;

    let storage_tbl = lua.create_table()?;
    storage_tbl.set(
        "get",
        lua.create_function(|lua, key: LuaString| {
            storage::get(&text(&key)?)
                .map(|bytes| lua.create_string(&bytes))
                .transpose()
        })?,
    )?;
    storage_tbl.set(
        "set",
        lua.create_function(|_, (key, value): (LuaString, LuaString)| {
            host(storage::set(&text(&key)?, value.as_bytes().as_ref()))
        })?,
    )?;
    storage_tbl.set(
        "remove",
        lua.create_function(|_, key: LuaString| host(storage::remove(&text(&key)?)))?,
    )?;
    env.set("storage", storage_tbl)?;

    let config_tbl = lua.create_table()?;
    config_tbl.set(
        "get_int",
        lua.create_function(|_, key: LuaString| Ok(config::get_int(&text(&key)?)))?,
    )?;
    config_tbl.set(
        "get_float",
        lua.create_function(|_, key: LuaString| Ok(config::get_float(&text(&key)?)))?,
    )?;
    config_tbl.set(
        "get_bool",
        lua.create_function(|_, key: LuaString| Ok(config::get_bool(&text(&key)?)))?,
    )?;
    config_tbl.set(
        "get_text",
        lua.create_function(|_, key: LuaString| Ok(config::get_text(&text(&key)?)))?,
    )?;
    env.set("config", config_tbl)?;

    let script_tbl = lua.create_table()?;
    script_tbl.set(
        "register_function",
        lua.create_function(|_, (name, params, returns): (LuaString, Table, LuaString)| {
            host(script::register(
                &text(&name)?,
                &parameters(&params)?,
                param_type(&text(&returns)?)?,
            ))
        })?,
    )?;
    if crate::is_v02_or_newer() {
        script_tbl.set(
            "call",
            lua.create_function(
                |lua, (name, on_ref, args_tbl): (LuaString, Option<u32>, Option<Table>)| {
                    let mut args = Vec::new();
                    if let Some(tbl) = args_tbl {
                        let len = tbl.raw_len();
                        if len > 16 {
                            return Err(Error::runtime("too many script.call arguments"));
                        }
                        for i in 1..=len {
                            let v: Value = tbl.get(i)?;
                            args.push(payload::script_value(lua, v)?);
                        }
                    }
                    let out = host(script::call(&text(&name)?, on_ref, &args))?;
                    payload::lua_value(lua, out)
                },
            )?,
        )?;
    }
    env.set("script", script_tbl)?;

    let events_tbl = lua.create_table()?;
    events_tbl.set(
        "subscribe",
        lua.create_function(
            |_, (kind, subject, form): (LuaString, Option<u32>, Option<u32>)| {
                host(events::subscribe(payload::filter(
                    &text(&kind)?,
                    subject,
                    form,
                )?))
            },
        )?,
    )?;
    events_tbl.set(
        "unsubscribe",
        lua.create_function(
            |_, (kind, subject, form): (LuaString, Option<u32>, Option<u32>)| {
                host(events::unsubscribe(payload::filter(
                    &text(&kind)?,
                    subject,
                    form,
                )?))
            },
        )?,
    )?;
    env.set("events", events_tbl)?;

    let hooks_tbl = lua.create_table()?;
    hooks_tbl.set(
        "register",
        lua.create_function(|_, kind: LuaString| {
            host(hooks::register(payload::hook_kind(&text(&kind)?)?))
        })?,
    )?;
    env.set("hooks", hooks_tbl)?;

    let ui_tbl = lua.create_table()?;
    ui_tbl.set(
        "show_message",
        lua.create_function(|_, message: LuaString| host(ui::show_message(&text(&message)?)))?,
    )?;
    env.set("ui", ui_tbl)?;

    install_game(lua, &env)
}

fn install_game(lua: &Lua, env: &Table) -> Result<()> {
    let globals_tbl = lua.create_table()?;
    globals_tbl.set("get", lua.create_function(|_, id: u32| host(globals::get(id)))?)?;
    globals_tbl.set(
        "set",
        lua.create_function(|_, (id, value): (u32, f32)| host(globals::set(id, value)))?,
    )?;
    env.set("globals", globals_tbl)?;

    let quests_tbl = lua.create_table()?;
    quests_tbl.set("stage", lua.create_function(|_, id: u32| host(quests::stage(id)))?)?;
    quests_tbl.set(
        "is_stage_done",
        lua.create_function(|_, (id, stage): (u32, u16)| Ok(quests::is_stage_done(id, stage)))?,
    )?;
    quests_tbl.set(
        "is_running",
        lua.create_function(|_, id: u32| Ok(quests::is_running(id)))?,
    )?;
    quests_tbl.set(
        "variable",
        lua.create_function(|lua, (id, name): (u32, LuaString)| {
            payload::lua_value(lua, host(quests::variable(id, &text(&name)?))?)
        })?,
    )?;
    quests_tbl.set(
        "set_stage",
        lua.create_function(|_, (id, stage): (u32, u16)| host(quests::set_stage(id, stage)))?,
    )?;
    quests_tbl.set(
        "set_variable",
        lua.create_function(|lua, (id, name, value): (u32, LuaString, Value)| {
            host(quests::set_variable(
                id,
                &text(&name)?,
                &payload::script_value(lua, value)?,
            ))
        })?,
    )?;
    quests_tbl.set("start", lua.create_function(|_, id: u32| host(quests::start(id)))?)?;
    quests_tbl.set("stop", lua.create_function(|_, id: u32| host(quests::stop(id)))?)?;
    env.set("quests", quests_tbl)?;

    let actors_tbl = lua.create_table()?;
    actors_tbl.set(
        "get_av",
        lua.create_function(|_, (id, av): (u32, LuaString)| {
            host(actors::get_av(id, &text(&av)?))
        })?,
    )?;
    actors_tbl.set(
        "get_base_av",
        lua.create_function(|_, (id, av): (u32, LuaString)| {
            host(actors::get_base_av(id, &text(&av)?))
        })?,
    )?;
    actors_tbl.set("is_dead", lua.create_function(|_, id: u32| Ok(actors::is_dead(id)))?)?;
    actors_tbl.set("level", lua.create_function(|_, id: u32| host(actors::level(id)))?)?;
    actors_tbl.set("race", lua.create_function(|_, id: u32| host(actors::race(id)))?)?;
    actors_tbl.set(
        "is_female",
        lua.create_function(|_, id: u32| host(actors::is_female(id)))?,
    )?;
    actors_tbl.set(
        "faction_rank",
        lua.create_function(|_, (id, faction): (u32, u32)| Ok(actors::faction_rank(id, faction)))?,
    )?;
    actors_tbl.set("equipped", lua.create_function(|_, id: u32| Ok(actors::equipped(id)))?)?;
    actors_tbl.set(
        "in_combat",
        lua.create_function(|_, id: u32| Ok(actors::in_combat(id)))?,
    )?;
    actors_tbl.set(
        "combat_target",
        lua.create_function(|_, id: u32| Ok(actors::combat_target(id)))?,
    )?;
    actors_tbl.set(
        "set_av",
        lua.create_function(|_, (id, av, value): (u32, LuaString, f64)| {
            host(actors::set_av(id, &text(&av)?, value))
        })?,
    )?;
    actors_tbl.set(
        "mod_av",
        lua.create_function(|_, (id, av, delta): (u32, LuaString, f64)| {
            host(actors::mod_av(id, &text(&av)?, delta))
        })?,
    )?;
    actors_tbl.set(
        "damage_av",
        lua.create_function(|_, (id, av, value): (u32, LuaString, f64)| {
            host(actors::damage_av(id, &text(&av)?, value))
        })?,
    )?;
    actors_tbl.set(
        "restore_av",
        lua.create_function(|_, (id, av, value): (u32, LuaString, f64)| {
            host(actors::restore_av(id, &text(&av)?, value))
        })?,
    )?;
    actors_tbl.set(
        "equip",
        lua.create_function(|_, (id, item, silent): (u32, u32, Option<bool>)| {
            host(actors::equip(id, item, silent.unwrap_or(false)))
        })?,
    )?;
    actors_tbl.set(
        "unequip",
        lua.create_function(|_, (id, item, silent): (u32, u32, Option<bool>)| {
            host(actors::unequip(id, item, silent.unwrap_or(false)))
        })?,
    )?;
    actors_tbl.set(
        "kill",
        lua.create_function(|_, (id, killer): (u32, Option<u32>)| host(actors::kill(id, killer)))?,
    )?;
    actors_tbl.set(
        "start_combat",
        lua.create_function(|_, (id, target): (u32, u32)| host(actors::start_combat(id, target)))?,
    )?;
    env.set("actors", actors_tbl)?;

    // `refs` (#8681): the WIT interface, positions and angles as `{x, y, z}`.
    fn vec3_out(lua: &Lua, v: types::Vec3) -> Result<Table> {
        let t = lua.create_table()?;
        t.set("x", v.x)?;
        t.set("y", v.y)?;
        t.set("z", v.z)?;
        Ok(t)
    }
    fn vec3_in(t: &Table) -> Result<types::Vec3> {
        let get = |k: &str| -> Result<f32> {
            let v: f64 = t.get(k)?;
            if !v.is_finite() {
                return Err(Error::runtime(format!("{k} must be finite")));
            }
            Ok(v as f32)
        };
        Ok(types::Vec3 { x: get("x")?, y: get("y")?, z: get("z")? })
    }
    let refs_tbl = lua.create_table()?;
    refs_tbl.set("base", lua.create_function(|_, r: u32| host(refs::base(r)))?)?;
    refs_tbl.set("position", lua.create_function(|lua, r: u32| vec3_out(lua, host(refs::position(r))?))?)?;
    refs_tbl.set("angle", lua.create_function(|lua, r: u32| vec3_out(lua, host(refs::angle(r))?))?)?;
    refs_tbl.set("cell", lua.create_function(|_, r: u32| host(refs::cell(r)))?)?;
    refs_tbl.set("is_disabled", lua.create_function(|_, r: u32| Ok(refs::is_disabled(r)))?)?;
    refs_tbl.set("is_3d_loaded", lua.create_function(|_, r: u32| Ok(refs::is_3d_loaded(r)))?)?;
    refs_tbl.set("distance", lua.create_function(|_, (a, b): (u32, u32)| host(refs::distance(a, b)))?)?;
    refs_tbl.set(
        "move_to",
        lua.create_function(|_, (r, target, offset): (u32, u32, Option<Table>)| {
            let offset = match offset {
                Some(t) => vec3_in(&t)?,
                None => types::Vec3 { x: 0.0, y: 0.0, z: 0.0 },
            };
            host(refs::move_to(r, target, offset))
        })?,
    )?;
    refs_tbl.set(
        "set_position",
        lua.create_function(|_, (r, p): (u32, Table)| host(refs::set_position(r, vec3_in(&p)?)))?,
    )?;
    refs_tbl.set("enable", lua.create_function(|_, (r, fade): (u32, Option<bool>)| host(refs::enable(r, fade.unwrap_or(false))))?)?;
    refs_tbl.set("disable", lua.create_function(|_, (r, fade): (u32, Option<bool>)| host(refs::disable(r, fade.unwrap_or(false))))?)?;
    refs_tbl.set(
        "place_at",
        lua.create_function(|_, (base, at, count): (u32, u32, Option<i32>)| host(refs::place_at(base, at, count.unwrap_or(1))))?,
    )?;
    refs_tbl.set("player", lua.create_function(|_, ()| Ok(refs::player()))?)?;
    env.set("refs", refs_tbl)?;

    let inv_tbl = lua.create_table()?;
    inv_tbl.set(
        "count",
        lua.create_function(|_, (holder, item): (u32, u32)| Ok(inventory::count(holder, item)))?,
    )?;
    inv_tbl.set(
        "items",
        lua.create_function(|lua, holder: u32| {
            let result = lua.create_table()?;
            for (index, stack) in inventory::items(holder).into_iter().enumerate() {
                let entry = lua.create_table()?;
                entry.set("item", stack.item)?;
                entry.set("count", stack.count)?;
                result.set(index + 1, entry)?;
            }
            Ok(result)
        })?,
    )?;
    inv_tbl.set(
        "add",
        lua.create_function(
            |_, (holder, item, count, silent): (u32, u32, i32, Option<bool>)| {
                host(inventory::add(holder, item, count, silent.unwrap_or(false)))
            },
        )?,
    )?;
    inv_tbl.set(
        "remove",
        lua.create_function(
            |_, (holder, item, count, silent): (u32, u32, i32, Option<bool>)| {
                host(inventory::remove(
                    holder,
                    item,
                    count,
                    silent.unwrap_or(false),
                ))
            },
        )?,
    )?;
    if crate::api_version_tuple() >= (0, 4, 0) {
        inv_tbl.set(
            "set_rules",
            lua.create_function(|lua, (container, rules): (Value, Option<Table>)| {
                let parse = || -> Result<_> {
                    Ok((
                        inventory_number(container)?,
                        rules.as_ref().map(container_rules).transpose()?,
                    ))
                };
                let result = parse()
                    .map_err(|e| types::Error {
                        code: types::ErrorCode::InvalidArg,
                        message: e.to_string(),
                    })
                    .and_then(|(id, rules)| {
                        nvforever_codemod::v04::container_rules::set_rules(id, rules.as_ref())
                    });
                match result {
                    Ok(()) => crate::api_v02::multi_ok_unit(),
                    Err(e) => crate::api_v02::multi_err(lua, e),
                }
            })?,
        )?;
    }
    env.set("inventory", inv_tbl)?;

    let forms_tbl = lua.create_table()?;
    forms_tbl.set(
        "resolve",
        lua.create_function(|_, (plugin, local_id): (LuaString, u32)| {
            host(nvforever_codemod::forms::resolve(&text(&plugin)?, local_id))
        })?,
    )?;
    forms_tbl.set(
        "by_editor_id",
        lua.create_function(|_, name: LuaString| {
            Ok(nvforever_codemod::forms::by_editor_id(&text(&name)?))
        })?,
    )?;
    if crate::is_v03_or_newer() {
        forms_tbl.set(
            "weight",
            lua.create_function(|_, id: u32| Ok(nvforever_codemod::forms::weight(id)))?,
        )?;
        forms_tbl.set(
            "keywords_or_flags",
            lua.create_function(|_, id: u32| {
                use nvforever_codemod::forms;
                // Only the Luau helper includes item kinds. Keep the 0.1 import unchanged.
                let mut flags = forms::keywords_or_flags(id);
                match forms::form_type(id).as_deref() {
                    Ok("WEAP") => flags.push("Weapon".into()),
                    Ok("ARMO") => flags.push("Armor".into()),
                    _ => return Ok(flags),
                }
                flags.sort_unstable();
                Ok(flags)
            })?,
        )?;
    }
    forms_tbl.set(
        "value",
        lua.create_function(|lua, id: u32| payload::lua_value(lua, types::Value::Form(id)))?,
    )?;
    env.set("forms", forms_tbl)?;

    Ok(())
}

fn param_type(name: &str) -> Result<script::ParamType> {
    use script::ParamType::*;
    Ok(match name {
        "int" => Int,
        "number" => Number,
        "form" => Form,
        "ref" => Ref,
        "text" => Text,
        "actor-value" => ActorValue,
        "any" => Any,
        _ => return Err(Error::runtime(format!("unknown parameter type {name:?}"))),
    })
}

fn parameters(params: &Table) -> Result<Vec<script::Param>> {
    let len = params.raw_len();
    if len > 16 {
        return Err(Error::runtime("too many function parameters"));
    }
    let mut out = Vec::with_capacity(len);
    for index in 1..=len {
        let param: Table = params.get(index)?;
        let name: LuaString = param.get("name")?;
        let kind: LuaString = param.get("kind")?;
        let optional: Option<bool> = param.get("optional")?;
        out.push(script::Param {
            name: text(&name)?.to_owned(),
            kind: param_type(&text(&kind)?)?,
            optional: optional.unwrap_or(false),
        });
    }
    Ok(out)
}
