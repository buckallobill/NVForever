// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use nvforever_codemod::v02::attachments as api;

struct Attachment(u64);
impl UserData for Attachment {}

fn token(value: &AnyUserData) -> Result<u64> {
    Ok(value.borrow::<Attachment>()?.0)
}

pub(super) fn release(value: &Value) -> Result<std::result::Result<(), HostError>> {
    if let Value::UserData(ud) = value {
        if ud.is::<Attachment>() {
            return Ok(api::detach_actor(
                token(ud)?,
                api::ExitOptions {
                    exit_offset: None,
                    safe_drop: true,
                    impulse: None,
                },
            )
            .map(|_| ()));
        }
    }
    Ok(mod_scope::release_handle(handle(value)?))
}

fn patch(t: &Table) -> Result<api::Patch> {
    Ok(api::Patch {
        local_offset: opt_vec3(t, "local_offset")?,
        actor_offset: opt_vec3(t, "actor_offset")?,
        exit_offset: opt_vec3(t, "exit_offset")?,
        local_rot: match t.get::<Value>("local_rot")? {
            Value::Nil => None,
            v => Some(parse_quat_luau(&v, "local_rot")?),
        },
        camera_smoothing: opt_f32(t, "camera_smoothing")?,
        first_person: opt_bool(t, "first_person")?,
    })
}

pub(super) fn install(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "attach_actor",
        lua.create_function(|lua, t: Table| {
            let a: Table = t.get("anchor")?;
            let target = match (
                a.get::<Value>("rig")?,
                a.get::<Value>("vehicle")?,
                a.get::<Option<u32>>("ref")?,
            ) {
                (Value::UserData(r), Value::Nil, None) => api::Anchor::Rig(api::RigAnchor {
                    token: crate::api_v03::extract_anim_ik_handle(&Value::UserData(r))?.token,
                    bone: opt_str(&a, "bone")?,
                }),
                (Value::Nil, Value::UserData(v), None) => {
                    api::Anchor::Vehicle(api::VehicleAnchor {
                        vehicle: handle(&Value::UserData(v))?,
                        seat: a.get::<Option<u32>>("seat")?.unwrap_or(0),
                    })
                }
                (Value::Nil, Value::Nil, Some(id)) => api::Anchor::Reference(id),
                _ => return Err(Error::runtime("expected one rig, vehicle or ref anchor")),
            };
            let spec = api::Spec {
                actor: t.get("actor")?,
                target,
                options: patch(&t)?,
                carry_velocity: opt_bool(&t, "carry_velocity")?.unwrap_or(true),
                gunner: opt_bool(&t, "gunner")?.unwrap_or(false),
                yaw_limit: opt_f32(&t, "yaw_limit")?.unwrap_or(std::f32::consts::PI),
                pitch_limit: opt_f32(&t, "pitch_limit")?.unwrap_or(std::f32::consts::FRAC_PI_2),
                pose: opt_str(&t, "pose")?,
                fall_speed: opt_f32(&t, "fall_speed")?,
            };
            match api::attach_actor(&spec) {
                Ok(id) => Ok(MultiValue::from_iter([Value::UserData(
                    lua.create_userdata(Attachment(id))?,
                )])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "update_attachment",
        lua.create_function(|lua, (h, t): (AnyUserData, Table)| {
            match api::update_attachment(token(&h)?, patch(&t)?) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "detach_actor",
        lua.create_function(|lua, (h, t): (AnyUserData, Option<Table>)| {
            let t = match t {
                Some(t) => t,
                None => lua.create_table()?,
            };
            let impulse = match t.get::<Option<Table>>("ragdoll")? {
                Some(r) => Some(opt_vec3(&r, "impulse")?.unwrap_or(Vec3 {
                    x: 0.,
                    y: 0.,
                    z: 0.,
                })),
                None => None,
            };
            let exit = api::ExitOptions {
                exit_offset: opt_vec3(&t, "exit_offset")?,
                safe_drop: opt_bool(&t, "safe_drop")?.unwrap_or(true),
                impulse,
            };
            match api::detach_actor(token(&h)?, exit) {
                Ok(Some(p)) => Ok(MultiValue::from_iter([Value::Table(vec3_table(lua, p)?)])),
                Ok(None) => Ok(MultiValue::from_iter([Value::Nil])),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    lib.set(
        "take_events",
        lua.create_function(|lua, ()| {
            let rows = match api::take_events() {
                Ok(rows) => rows,
                Err(e) => return multi_err(lua, e),
            };
            let out = lua.create_table()?;
            for row in rows {
                let t = lua.create_table()?;
                t.set("actor", row.actor)?;
                t.set("kind", if row.attached { "attach" } else { "detach" })?;
                t.set("reason", row.reason)?;
                t.set("position", vec3_table(lua, row.position)?)?;
                t.set("pose", row.pose)?;
                out.push(t)?;
            }
            Ok(MultiValue::from_iter([Value::Table(out)]))
        })?,
    )?;
    lua.globals().set("attachments", lib)
}
