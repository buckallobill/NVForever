// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use nvforever_codemod::{v02::rig_collision as api, v04::local_rig_colliders as local};

fn shape(t: Table) -> Result<api::Shape> {
    let geometry = match t.get::<String>("kind")?.as_str() {
        "sphere" => api::Primitive::Sphere(t.get("radius")?),
        "capsule" => api::Primitive::Capsule(api::Capsule {
            radius: t.get("radius")?,
            half_height: t.get("half_height")?,
        }),
        "box" => api::Primitive::Box(parse_vec3_value(
            &t.get::<Value>("half_extents")?,
            "half_extents",
        )?),
        _ => return Err(Error::runtime("expected sphere, capsule or box")),
    };
    Ok(api::Shape {
        geometry,
        bone: opt_str(&t, "bone")?,
        local_offset: parse_vec3_value(&t.get::<Value>("local_offset")?, "local_offset")?,
        local_rot: match t.get::<Value>("local_rot")? {
            Value::Nil => None,
            v => {
                let q = parse_quat_luau(&v, "local_rot")?;
                Some(Quat {
                    x: q.x,
                    y: q.y,
                    z: q.z,
                    w: q.w,
                })
            }
        },
    })
}

fn shapes(t: &Table) -> Result<Vec<api::Shape>> {
    t.get::<Table>("shapes")?.sequence_values::<Table>().take(17).map(|v| shape(v?)).collect()
}

pub(super) fn install(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "set_rig_colliders",
        lua.create_function(|lua, (rig, t): (Value, Table)| {
            let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
            let collides_with = match opt_str(&t, "collides_with")?.as_deref().unwrap_or("actors") {
                "actors" => api::Mask::Actors,
                "all" => api::Mask::All,
                "world-only" => api::Mask::WorldOnly,
                _ => return Err(Error::runtime("unknown rig collision mask")),
            };
            let shapes = shapes(&t)?;
            let ignore = match t.get::<Option<Table>>("ignore")? {
                Some(ids) => ids
                    .sequence_values::<u32>()
                    .take(33)
                    .collect::<Result<Vec<_>>>()?,
                None => vec![],
            };
            match api::set_rig_colliders(
                token,
                &api::Spec {
                    shapes,
                    ignore,
                    collides_with,
                },
            ) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "clear_rig_colliders",
        lua.create_function(|lua, rig: Value| {
            match api::clear_rig_colliders(crate::api_v03::extract_anim_ik_handle(&rig)?.token) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "set_local_rig_colliders",
        lua.create_function(|lua, (rig, t): (Value, Table)| {
            let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
            match local::set_local_rig_colliders(token, &shapes(&t)?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "clear_local_rig_colliders",
        lua.create_function(|lua, rig: Value| {
            match local::clear_local_rig_colliders(crate::api_v03::extract_anim_ik_handle(&rig)?.token) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    if crate::api_version_tuple() >= (0, 4, 0) {
        install_spaces(lua, &lib)?;
    }
    lua.globals().set("rig_collision", lib)
}

fn install_spaces(lua: &Lua, lib: &Table) -> Result<()> {
    use nvforever_codemod::v04::moving_spaces as walk;
    use crate::api_v03::{checked_f32, checked_u32};
    let byte = |v: &Value, field: &str| u8::try_from(checked_u32(v, field)?)
        .map_err(|_| Error::runtime(format!("{field} must be an integer in 0..255")));
    lib.set("draw_walker", lua.create_function(move |lua, (rig, peer, ticket, pose): (Value, Value, Value, Option<Table>)| {
        let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
        let pose = pose.map(|p| -> Result<_> {
            let flag = |name: &str| match p.get::<Value>(name)? {
                Value::Boolean(v) => Ok(v),
                _ => Err(Error::runtime(format!("{name} must be a boolean"))),
            };
            Ok(walk::WalkerPose {
                feet: parse_vec3_value(&Value::Table(p.clone()), "walker")?,
                yaw: checked_f32(&p.get::<Value>("yaw")?, "yaw")?,
                crouched: flag("crouched")?, grounded: flag("grounded")?,
            })
        }).transpose()?;
        match walk::draw_walker(token, byte(&peer, "peer")?, checked_u32(&ticket, "ticket")?, pose) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    lib.set("enter_space", lua.create_function(move |lua, (rig, boxes, feet, yaw): (Value, Table, Value, f32)| {
        let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
        let count = boxes.pairs::<Value, Value>().take(49).count();
        let mut parts = Vec::new();
        for b in boxes.sequence_values::<Table>().take(49) {
            let b = b?;
            parts.push(walk::Solid {
                center: parse_vec3_value(&b.get::<Value>("center")?, "center")?,
                half: parse_vec3_value(&b.get::<Value>("half")?, "half")?,
                gate: match b.get::<Value>("gate")? { Value::Nil => 0, v => byte(&v, "gate")? },
            });
        }
        if count != parts.len() {
            return Err(Error::runtime("space boxes must be a dense array"));
        }
        match walk::enter_space(token, &parts, parse_vec3_value(&feet, "feet")?, yaw) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    lib.set("drive_space", lua.create_function(move |lua, (rig, v, w, mask): (Value, Value, Value, Value)| {
        let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
        match walk::drive_space(token, parse_vec3_value(&v, "velocity")?, parse_vec3_value(&w, "omega")?, byte(&mask, "closed")?) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    lib.set("leave_space", lua.create_function(|lua, (rig, at, air): (Value, Value, bool)| {
        let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
        let pos = match at { Value::Nil => None, v => Some(parse_vec3_value(&v, "outside")?) };
        match walk::leave_space(token, pos, air) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    lib.set("space_state", lua.create_function(|lua, rig: Value| {
        let token = crate::api_v03::extract_anim_ik_handle(&rig)?.token;
        match walk::space_state(token) {
            Ok(Some(w)) => {
                let t = lua.create_table()?;
                t.set("x", w.feet.x)?;
                t.set("y", w.feet.y)?;
                t.set("z", w.feet.z)?;
                t.set("yaw", w.yaw)?;
                t.set("grounded", w.grounded)?;
                t.set("crouched", w.crouched)?;
                t.set("closed", w.closed)?;
                Ok(MultiValue::from_iter([Value::Table(t)]))
            }
            Ok(None) => Ok(MultiValue::from_iter([Value::Nil])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    Ok(())
}
