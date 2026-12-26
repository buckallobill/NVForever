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
    lua.globals().set("rig_collision", lib)
}
