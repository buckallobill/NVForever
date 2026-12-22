// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::api_v03::{
    checked_f32, checked_u32, multi_err, multi_ok_unit, opt_checked_bool, opt_checked_f32,
};
use mlua::{Error, Lua, Result, Table, Value};
use nvforever_codemod::v04::cloth::{self, Drape, Region, Sheet, Support};

fn region(t: Table) -> Result<Region> {
    let number = |key: &str| checked_f32(&t.get::<Value>(key)?, key);
    let count = |key: &str| checked_u32(&t.get::<Value>(key)?, key);
    Ok(Region {
        leg_margin: number("leg_margin")?,
        near_leg_looseness: number("near_leg_looseness")?,
        hip_margin: number("hip_margin")?,
        min_panel: count("min_panel")?,
        strip_width: number("strip_width")?,
        strip_thickness: number("strip_thickness")?,
        strip_below: number("strip_below")?,
        strip_above: number("strip_above")?,
        strip_weight: number("strip_weight")?,
        seam_margin: number("seam_margin")?,
        sample_weight: number("sample_weight")?,
        sample_quantile: number("sample_quantile")?,
        min_samples: count("min_samples")?,
        min_radius: number("min_radius")?,
        lower_weight: number("lower_weight")?,
        hem_fraction: number("hem_fraction")?,
        hem_band: number("hem_band")?,
        strip_enabled: t.get("strip_enabled")?,
        shared_hem: t.get("shared_hem")?,
        inherit_support: opt_checked_bool(&t, "inherit_support", false)?,
    })
}

fn drape(t: Table) -> Result<Drape> {
    let number = |key: &str| checked_f32(&t.get::<Value>(key)?, key);
    let count = |key: &str| checked_u32(&t.get::<Value>(key)?, key);
    Ok(Drape {
        sectors: count("sectors")?,
        seg: number("seg")?,
        blend: number("blend")?,
        waist_pin: number("waist_pin")?,
        hem_pin: number("hem_pin")?,
        hem_lift: opt_checked_f32(&t, "hem_lift")?.unwrap_or(0.0),
        min_len: number("min_len")?,
        max_links: count("max_links")?,
        min_members: count("min_members")?,
        sample_span: number("sample_span")?,
        mass: number("mass")?,
        damping: number("damping")?,
        wind: number("wind")?,
        radius: number("radius")?,
        swing: number("swing")?,
        stiffness: number("stiffness")?,
        tie_slack: number("tie_slack")?,
        tie_stiffness: number("tie_stiffness")?,
    })
}

fn sheet(t: Table) -> Result<Sheet> {
    let number = |key: &str| checked_f32(&t.get::<Value>(key)?, key);
    let count = |key: &str| checked_u32(&t.get::<Value>(key)?, key);
    Ok(Sheet {
        strips: count("strips")?,
        knots: count("knots")?,
        min_span: number("min_span")?,
        edge_fraction: number("edge_fraction")?,
        pole_height: number("pole_height")?,
        pole_inset: number("pole_inset")?,
        pole_width: number("pole_width")?,
        pole_gap: number("pole_gap")?,
        rod_margin: number("rod_margin")?,
        rod_min: number("rod_min")?,
        rod_max: number("rod_max")?,
        rod_height: number("rod_height")?,
        rod_overlap: number("rod_overlap")?,
        frame_margin: number("frame_margin")?,
        frame_min: number("frame_min")?,
        frame_max: number("frame_max")?,
        hull_depth: number("hull_depth")?,
        fade: number("fade")?,
        min_free: number("min_free")?,
        min_members: count("min_members")?,
        cap_fraction: number("cap_fraction")?,
        cap_limit: number("cap_limit")?,
        normal_weight: number("normal_weight")?,
        damping: number("damping")?,
        wind: number("wind")?,
        swing: number("swing")?,
        stiffness: number("stiffness")?,
        tie_slack: number("tie_slack")?,
        tie_stiffness: number("tie_stiffness")?,
    })
}

pub fn install(lua: &Lua) -> Result<()> {
    let api = lua.create_table()?;
    api.set(
        "set_wind",
        lua.create_function(|lua, t: Table| {
            let number = |key: &str| checked_f32(&t.get::<Value>(key)?, key);
            let field = cloth::WindField {
                acceleration: number("acceleration")?,
                min_breeze: number("min_breeze")?,
                gust_base: number("gust_base")?,
                gust_amplitude: number("gust_amplitude")?,
                gust_frequency: number("gust_frequency")?,
                mod_frequency: number("mod_frequency")?,
                mod_phase: number("mod_phase")?,
                subtle: number("subtle")?,
                medium: number("medium")?,
                high: number("high")?,
            };
            match cloth::set_wind(field) {
                Ok(()) => multi_ok_unit(),
                Err(e) => multi_err(lua, e),
            }
        })?,
    )?;
    api.set(
        "register_outfit",
        lua.create_function(
            |lua, (path, base, rules, links): (String, bool, Table, Table)| {
                match cloth::register_outfit(&path, base, region(rules)?, drape(links)?) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    api.set(
        "register_placed",
        lua.create_function(
            |lua, (path, base, kind, panel): (String, bool, String, Table)| {
                let kind = match kind.as_str() {
                    "tent" => Support::Tent,
                    "banner" => Support::Banner,
                    "flag" => Support::Flag,
                    _ => return Err(Error::runtime("expected tent, banner or flag")),
                };
                match cloth::register_placed(&path, base, kind, sheet(panel)?) {
                    Ok(()) => multi_ok_unit(),
                    Err(e) => multi_err(lua, e),
                }
            },
        )?,
    )?;
    api.set(
        "disable",
        lua.create_function(|lua, path: String| match cloth::disable(&path) {
            Ok(()) => multi_ok_unit(),
            Err(e) => multi_err(lua, e),
        })?,
    )?;
    lua.globals().set("cloth", api)
}
