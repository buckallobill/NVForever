// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `surface` table (API 0.4). Channels, wipe groups and sheet cells count from 1 here.
use super::*;
use nvforever_codemod::v04::surface as api;

fn target(v: &Value) -> Result<api::Target> {
    match v {
        Value::String(id) => Ok(api::Target::PersistId(text(id)?)),
        Value::Table(t) => {
            if let Some(id) = t.get::<Option<u32>>("reference")? {
                Ok(api::Target::Reference(id))
            } else if let Some(id) = t.get::<Option<u32>>("item")? {
                Ok(api::Target::Item(id))
            } else {
                Err(Error::runtime("expected a handle or a persist_id"))
            }
        }
        v => Ok(api::Target::Handle(object_handle(v)?)),
    }
}

/// A count from 1 as the index from 0.
fn index(n: u8, what: &str) -> Result<u8> {
    n.checked_sub(1).ok_or_else(|| Error::runtime(format!("{what} counts from 1")))
}

fn color(v: &Value, field: &str) -> Result<(f32, f32, f32)> {
    let c = parse_rgb_value(v, field)?;
    Ok((c.r, c.g, c.b))
}

fn pair<T: mlua::FromLua>(t: &Table) -> Result<(T, T)> {
    Ok((t.get(1)?, t.get(2)?))
}

fn space(t: &Table) -> Result<api::Space> {
    match opt_str(t, "space")?.as_deref() {
        None | Some("world") => Ok(api::Space::World),
        Some("rest") => Ok(api::Space::Rest),
        Some(_) => Err(Error::runtime("space must be \"world\" or \"rest\"")),
    }
}

fn mask(v: &Value) -> Result<api::Mask> {
    match v {
        Value::Nil => Ok(api::Mask::Full),
        Value::String(s) if text(s)? == "up" => Ok(api::Mask::Up),
        Value::Table(t) => {
            if let Some(range) = t.get::<Option<Table>>("height")? {
                return Ok(api::Mask::Height(pair(&range)?));
            }
            Ok(api::Mask::Map(api::MaskMap {
                map: req_str(t, "map")?,
                channel: index(t.get::<Option<u8>>("channel")?.unwrap_or(1), "channel")?,
                uv: t.get::<Option<u8>>("uv")?.unwrap_or(0),
            }))
        }
        _ => Err(Error::runtime("mask must be a map, a height range or \"up\"")),
    }
}

fn layer(t: &Table) -> Result<api::Layer> {
    let or = |key: &str, default: f32| Ok::<_, Error>(opt_f32(t, key)?.unwrap_or(default));
    Ok(api::Layer {
        name: req_str(t, "name")?,
        mask: mask(&t.get::<Value>("mask")?)?,
        color: match t.get::<Value>("color")? {
            Value::Nil => (1.0, 1.0, 1.0),
            v => color(&v, "color")?,
        },
        blend: match opt_str(t, "blend")?.as_deref() {
            None | Some("blend") => api::Blend::Blend,
            Some("multiply") => api::Blend::Multiply,
            Some(_) => return Err(Error::runtime("blend must be \"blend\" or \"multiply\"")),
        },
        cover: or("cover", 1.0)?,
        roughness: opt_f32(t, "roughness")?,
        metallic: opt_f32(t, "metallic")?,
        cutoff: or("cutoff", 0.5)?,
        softness: or("softness", 1.0)?,
        edge_detail: or("edge_detail", 0.0)?,
        strength: or("strength", 1.0)?,
        wipe: t.get::<Option<u8>>("wipe")?.map(|n| index(n, "wipe")).transpose()?,
        tile: match t.get::<Option<Table>>("tile")? {
            Some(t) => Some(api::Tile {
                color: req_str(&t, "color")?,
                normal: opt_str(&t, "normal")?,
                roughness: opt_str(&t, "roughness")?,
                size: opt_f32(&t, "size")?.unwrap_or(0.5),
            }),
            None => None,
        },
    })
}

fn material(t: &Table) -> Result<api::Material> {
    let layers = match t.get::<Option<Table>>("layers")? {
        // One more than there may be, so the host says what the limit is.
        Some(list) => list.sequence_values::<Table>().take(17).map(|l| layer(&l?)).collect::<Result<_>>()?,
        None => Vec::new(),
    };
    Ok(api::Material {
        base_map: opt_str(t, "base_map")?,
        base_color: match t.get::<Value>("base_color")? {
            Value::Nil => None,
            v => Some(color(&v, "base_color")?),
        },
        color_map: opt_str(t, "color_map")?,
        uv: t.get::<Option<u8>>("uv")?.unwrap_or(0),
        roughness: opt_f32(t, "roughness")?,
        metallic: opt_f32(t, "metallic")?,
        layers,
    })
}

/// A strength, or a table of new values.
fn layer_patch(v: &Value, name: &str) -> Result<api::LayerPatch> {
    let Value::Table(t) = v else {
        return Ok(api::LayerPatch { strength: Some(num(v, name)?), cutoff: None, color: None, roughness: None });
    };
    Ok(api::LayerPatch {
        strength: opt_f32(t, "strength")?,
        cutoff: opt_f32(t, "cutoff")?,
        color: match t.get::<Value>("color")? {
            Value::Nil => None,
            v => Some(color(&v, "color")?),
        },
        roughness: opt_f32(t, "roughness")?,
    })
}

fn patch(t: &Table) -> Result<api::Patch> {
    let mut out = api::Patch { materials: Vec::new(), layers: Vec::new() };
    if let Some(materials) = t.get::<Option<Table>>("materials")? {
        for entry in materials.pairs::<String, Value>().take(65) {
            let (name, look) = entry?;
            out.materials.push((name, match look {
                Value::Boolean(false) => None,
                Value::Table(t) => Some(material(&t)?),
                _ => return Err(Error::runtime("a material is a table, or false for the file's own look")),
            }));
        }
    }
    if let Some(layers) = t.get::<Option<Table>>("layers")? {
        for entry in layers.pairs::<String, Value>().take(65) {
            let (name, now) = entry?;
            let now = layer_patch(&now, &name)?;
            out.layers.push((name, now));
        }
    }
    // Table order is no order: the same call is the same write everywhere.
    out.materials.sort_by(|a, b| a.0.cmp(&b.0));
    out.layers.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn wipe(t: &Table) -> Result<api::WipeSpec> {
    let spot = match opt_vec3(t, "at")? {
        Some(at) => Some(api::Spot { at, radius: req_f32(t, "radius")?, space: space(t)? }),
        None => None,
    };
    let layers = t.get::<Table>("layers")?.sequence_values::<String>().take(65).collect::<Result<_>>()?;
    Ok(api::WipeSpec { spot, layers, amount: req_f32(t, "amount")? })
}

/// A name or a colour alone has the usual limits.
fn background(v: &Value) -> Result<Option<api::Background>> {
    let limits = match v {
        Value::Nil => return Ok(None),
        Value::Table(t) if t.contains_key("of")? => Some(t),
        _ => None,
    };
    let of = limits.map_or_else(|| Ok(v.clone()), |t| t.get::<Value>("of"))?;
    let (of, low, high) = match &of {
        Value::String(s) => match text(s)?.as_str() {
            "alpha" => (api::Ground::Alpha, 0.0, 1.0),
            "dark" => (api::Ground::Dark, 0.3, 0.45),
            "light" => (api::Ground::Light, 0.55, 0.7),
            _ => return Err(Error::runtime("background must be \"alpha\", \"dark\", \"light\" or a color")),
        },
        of => (api::Ground::Color(color(of, "background")?), 0.12, 0.25),
    };
    let or = |key: &str, usual: f32| limits.map_or(Ok(None), |t| opt_f32(t, key)).map(|v| v.unwrap_or(usual));
    Ok(Some(api::Background { of, low: or("low", low)?, high: or("high", high)? }))
}

fn mark(t: &Table) -> Result<api::MarkSpec> {
    let cells = |key: &str| Ok::<_, Error>(match t.get::<Option<Table>>(key)? {
        Some(t) => pair::<u8>(&t)?,
        None => (1, 1),
    });
    let cell = cells("cell")?;
    Ok(api::MarkSpec {
        sheet: req_str(t, "sheet")?,
        normal_map: opt_str(t, "normal_map")?,
        orm: opt_str(t, "orm")?,
        part: opt_str(t, "part")?,
        grid: cells("grid")?,
        cell: (index(cell.0, "cell")?, index(cell.1, "cell")?),
        at: parse_vec3_value(&t.get::<Value>("at")?, "at")?,
        normal: parse_vec3_value(&t.get::<Value>("normal")?, "normal")?,
        space: space(t)?,
        angle: opt_f32(t, "angle")?.unwrap_or(0.0),
        size: req_f32(t, "size")?,
        strength: opt_f32(t, "strength")?.unwrap_or(1.0),
        area: match t.get::<Option<Table>>("area")? {
            Some(a) => Some((a.get(1)?, a.get(2)?, a.get(3)?, a.get(4)?)),
            None => None,
        },
        background: background(&t.get::<Value>("background")?)?,
        tint: match t.get::<Value>("tint")? {
            Value::Nil => None,
            v => Some(color(&v, "tint")?),
        },
        brightness: opt_f32(t, "brightness")?,
        painted: t.get::<Option<bool>>("painted")?.unwrap_or(false),
    })
}

fn filter(v: &Value) -> Result<api::MarkFilter> {
    match v {
        Value::String(s) if text(s)? == "all" => Ok(api::MarkFilter::All),
        Value::Table(t) if t.contains_key("part")? => Ok(api::MarkFilter::Part(req_str(t, "part")?)),
        Value::Table(t) => Ok(api::MarkFilter::Near((parse_vec3_value(&t.get::<Value>("near")?, "near")?, req_f32(t, "radius")?))),
        Value::Integer(_) | Value::Number(_) => Ok(api::MarkFilter::Id(id(v)?)),
        _ => Err(Error::runtime("expected a mark id, {near, radius}, {part} or \"all\"")),
    }
}

fn id(v: &Value) -> Result<u32> {
    crate::api_v03::checked_u32(v, "mark id")
}

fn done(lua: &Lua, r: std::result::Result<(), HostError>) -> Result<MultiValue> {
    match r {
        Ok(()) => multi_ok_unit(),
        Err(e) => multi_err(lua, e),
    }
}

fn info_table(lua: &Lua, info: api::SurfaceInfo) -> Result<Table> {
    let layers = lua.create_table()?;
    for l in info.layers {
        let t = lua.create_table()?;
        t.set("material", l.material)?;
        t.set("name", l.name)?;
        t.set("strength", l.strength)?;
        layers.push(t)?;
    }
    let marks = lua.create_table()?;
    for m in info.marks {
        let t = lua.create_table()?;
        t.set("id", m.id)?;
        t.set("sheet", m.sheet)?;
        t.set("cell", lua.create_sequence_from([m.cell.0 + 1, m.cell.1 + 1])?)?;
        t.set("at", vec3_table(lua, m.at)?)?;
        t.set("normal", vec3_table(lua, m.normal)?)?;
        t.set("angle", m.angle)?;
        t.set("size", m.size)?;
        t.set("strength", m.strength)?;
        t.set("parts", m.parts)?;
        marks.push(t)?;
    }
    let out = lua.create_table()?;
    out.set("layers", layers)?;
    out.set("marks", marks)?;
    Ok(out)
}

pub(crate) fn install(lua: &Lua) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set("set", lua.create_function(|lua, (of, t): (Value, Option<Table>)| {
        let p = t.as_ref().map(patch).transpose()?;
        done(lua, api::set_surface(&target(&of)?, p.as_ref()))
    })?)?;
    lib.set("wipe", lua.create_function(|lua, (of, t): (Value, Table)| {
        done(lua, api::wipe(&target(&of)?, &wipe(&t)?))
    })?)?;
    lib.set("add", lua.create_function(|lua, (of, t): (Value, Table)| {
        match api::add_mark(&target(&of)?, &mark(&t)?) {
            Ok(id) => Ok(MultiValue::from_iter([Value::Number(id.into())])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    lib.set("set_mark", lua.create_function(|lua, (of, mark, t): (Value, Value, Table)| {
        let p = api::MarkPatch { strength: opt_f32(&t, "strength")?, size: opt_f32(&t, "size")?, angle: opt_f32(&t, "angle")? };
        done(lua, api::set_mark(&target(&of)?, id(&mark)?, p))
    })?)?;
    lib.set("remove", lua.create_function(|lua, (of, which): (Value, Value)| {
        done(lua, api::remove_marks(&target(&of)?, &filter(&which)?))
    })?)?;
    lib.set("list", lua.create_function(|lua, of: Value| {
        match api::read_surface(&target(&of)?) {
            Ok(info) => Ok(MultiValue::from_iter([Value::Table(info_table(lua, info)?)])),
            Err(e) => multi_err(lua, e),
        }
    })?)?;
    lib.set("mirror", lua.create_function(|lua, (handle, id): (Value, Option<String>)| {
        done(lua, api::mirror(object_handle(&handle)?, id.as_deref()))
    })?)?;
    lua.globals().set("surface", lib)
}
