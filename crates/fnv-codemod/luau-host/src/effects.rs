// SPDX-License-Identifier: MIT OR Apache-2.0
//! API 0.4 additions to the existing actors, combat and vfx tables.
use super::*;
use nvforever_codemod::v04::{events_v04 as events, vfx_render_v04 as render};
use events::{EffectEvent, Observation};

fn spawn(lua: &Lua, actor: Option<u32>, t: Table) -> Result<MultiValue> {
    let options = render::DecalOptions {
        actor,
        bone: opt_str(&t, "bone")?,
        age: opt_f32(&t, "age")?.unwrap_or(0.0),
        grow_secs: opt_f32(&t, "grow_secs")?.unwrap_or(0.0),
        thickness: opt_f32(&t, "thickness")?.unwrap_or(4.0),
        gloss: opt_f32(&t, "gloss")?,
        normal_map: opt_str(&t, "normal_map")?,
        orm: opt_str(&t, "orm")?,
    };
    match render::spawn_surface_decal(&parse_decal_spec(&t)?, &options) {
        Ok(h) => wrap_handle(lua, h),
        Err(e) => multi_err(lua, e),
    }
}

pub(super) fn extended(t: &Table) -> Result<bool> {
    for k in ["bone", "age", "grow_secs", "thickness", "gloss", "normal_map", "orm", "actor"] {
        if t.contains_key(k)? { return Ok(true); }
    }
    Ok(false)
}

pub(super) fn world(lua: &Lua, t: Table) -> Result<MultiValue> {
    spawn(lua, t.get("actor")?, t)
}

pub(crate) fn install(lua: &Lua) -> Result<()> {
    let actors: Table = lua.globals().get("actors")?;
    actors.set("effect_profile", lua.create_function(|lua, actor: u32| {
        match events::effect_profile(actor) {
            Ok(Some(profile)) => {
                let t = lua.create_table()?;
                t.set("child", profile.child)?;
                t.set("kind", profile.kind)?;
                t.set("fluid", profile.fluid)?;
                Ok(MultiValue::from_vec(vec![Value::Table(t)]))
            }
            Ok(None) => Ok(MultiValue::from_vec(vec![Value::Nil])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    let combat: Table = lua.globals().get("combat")?;
    for (name, kind) in [
        ("on_impact", Observation::Impact),
        ("on_fragment_contact", Observation::FragmentContact),
        ("on_fragment_motion", Observation::FragmentMotion),
    ] {
        combat.set(name, lua.create_function(move |lua, cb: Option<mlua::Function>| {
            match events::observe_effects(kind, cb.is_some()) {
                Ok(()) => {
                    lua.set_named_registry_value(name, cb)?;
                    multi_ok_unit()
                }
                Err(e) => multi_err(lua, e),
            }
        })?)?;
    }
    let vfx: Table = lua.globals().get("vfx")?;
    vfx.set("set_default_impacts_hidden", lua.create_function(|lua, (kind, hidden): (String, bool)| {
        match render::set_default_impacts_hidden(&kind, hidden) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    vfx.set("spawn_actor_decal", lua.create_function(|lua, (actor, t): (u32, Table)| {
        spawn(lua, Some(actor), t)
    })?)?;
    vfx.set("spawn_material_decal", lua.create_function(|lua, (spec, normal, orm, gloss): (Table, String, String, f32)| {
        let t = lua.create_table()?;
        for pair in spec.pairs::<Value, Value>() {
            let (key, value) = pair?;
            t.raw_set(key, value)?;
        }
        t.set("normal_map", normal)?;
        t.set("orm", orm)?;
        t.set("gloss", gloss)?;
        world(lua, t)
    })?)?;
    Ok(())
}

pub(crate) fn dispatch(lua: &Lua, batch: Vec<EffectEvent>) -> Result<()> {
    for event in batch {
        let name = match &event {
            EffectEvent::Impact(_) => "on_impact",
            EffectEvent::Contact(_) => "on_fragment_contact",
            EffectEvent::Motion(_) => "on_fragment_motion",
        };
        let Some(cb) = lua.named_registry_value::<Option<mlua::Function>>(name)? else { continue };
        let t = lua.create_table()?;
        match event {
            EffectEvent::Impact(e) => {
                t.set("target", e.target)?;
                t.set("attacker", e.attacker)?;
                t.set("weapon", e.weapon)?;
                t.set("damage_kind", e.damage_kind)?;
                t.set("weapon_kind", e.weapon_kind)?;
                t.set("base_damage", e.base_damage)?;
                t.set("damage", e.damage)?;
                t.set("is_critical", e.is_critical)?;
                t.set("is_headshot", e.is_headshot)?;
                t.set("unarmed", e.unarmed)?;
                t.set("body_part", e.body_part)?;
                t.set("material", e.material)?;
                t.set("victim_kind", e.victim_kind)?;
                t.set("severed", e.severed)?;
                t.set("exploded", e.exploded)?;
                t.set("bone", e.bone)?;
                for (key, v) in [("hit_pos", e.hit_pos), ("direction", e.direction),
                    ("source_pos", e.source_pos), ("victim_pos", e.victim_pos), ("blast_center", e.blast_center)] {
                    if let Some(v) = v { t.set(key, vec3_table(lua, v)?)?; }
                }
            }
            EffectEvent::Contact(f) | EffectEvent::Motion(f) => {
                t.set("actor", f.actor)?;
                t.set("id", f.id)?;
                t.set("point", vec3_table(lua, f.point)?)?;
                if let Some(normal) = f.normal { t.set("normal", vec3_table(lua, normal)?)?; }
                t.set("velocity", vec3_table(lua, f.velocity)?)?;
                t.set("body_part", f.body_part)?;
                t.set("landed", f.landed)?;
            }
        }
        cb.call::<()>(t)?;
    }
    Ok(())
}
