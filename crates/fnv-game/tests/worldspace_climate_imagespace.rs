//! Live `SetWorldspaceClimate` (`WRLD CNAM`) and `SetWorldspaceImagespace` (`WRLD INAM`)
//! overrides across climate, weather, moon phase, night, imagespace, and `WNAM`/`PNAM`
//! child-worldspace inheritance consumers (`docs/spec-notes/jip-world-12.md`).

use fnv_extender::traits::*;
use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use fnv_world::index::parent_use;
use serde_json::Value as Json;

const WRLD_MAIN: u32 = 0xA10;
const PCELL_MAIN: u32 = 0xA11;
const EXT_MAIN: u32 = 0xA12;

const WRLD_CHILD_INHERIT: u32 = 0xA20;
const PCELL_INHERIT: u32 = 0xA21;
const EXT_INHERIT: u32 = 0xA22;

const WRLD_CHILD_OWN: u32 = 0xA30;
const PCELL_OWN: u32 = 0xA31;
const EXT_OWN: u32 = 0xA32;

const ROOM: u32 = 0xA40;

const CLMT_DEFAULT: u32 = 0x15F;
const CLMT_A: u32 = 0xA50;
const CLMT_B: u32 = 0xA51;
const CLMT_C: u32 = 0xA52;

const WTHR_CLEAR: u32 = 0xA60;
const WTHR_STORM: u32 = 0xA61;
const WTHR_GATED: u32 = 0xA62;

const IMGS_A: u32 = 0xA70;
const IMGS_B: u32 = 0xA71;
const IMGS_C: u32 = 0xA72;
const IMGS_CELL: u32 = 0xA73;

const GLOB_YEAR: u32 = 0x35;
const GLOB_MONTH: u32 = 0x36;
const GLOB_DAY: u32 = 0x37;
const GLOB_HOUR: u32 = 0x38;
const GLOB_DAYS: u32 = 0x39;
const GLOB_GATE: u32 = 0xA80;
const STAT_DUMMY: u32 = 0xA90;

fn edid(sig: &[u8; 4], fid: u32, name: &str, rest: &[fnv_esm::raw::Subrecord]) -> Vec<u8> {
    record(sig, 0, fid, &[vec![sub(b"EDID", z(name))], rest.to_vec()].concat())
}

fn wlst(entries: &[(u32, i32, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 12);
    for &(weather, chance, global) in entries {
        out.extend_from_slice(&weather.to_le_bytes());
        out.extend_from_slice(&chance.to_le_bytes());
        out.extend_from_slice(&global.to_le_bytes());
    }
    out
}

fn world_block(wrld: Vec<u8>, wrld_id: u32, pcell: Vec<u8>, ext: Vec<u8>) -> Vec<u8> {
    let children = group(wrld_id.to_le_bytes(), 1, &[pcell, group(0i32.to_le_bytes(), 4, &group(0i32.to_le_bytes(), 5, &ext))].concat());
    [wrld, children].concat()
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let globs = [
        edid(b"GLOB", GLOB_YEAR, "GameYear", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 2281.0f32.to_le_bytes().to_vec())]),
        edid(b"GLOB", GLOB_MONTH, "GameMonth", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 10.0f32.to_le_bytes().to_vec())]),
        edid(b"GLOB", GLOB_DAY, "GameDay", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 19.0f32.to_le_bytes().to_vec())]),
        edid(b"GLOB", GLOB_HOUR, "GameHour", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 10.0f32.to_le_bytes().to_vec())]),
        edid(b"GLOB", GLOB_DAYS, "GameDaysPassed", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 4.0f32.to_le_bytes().to_vec())]),
        edid(b"GLOB", GLOB_GATE, "WeatherGateGlob", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0.0f32.to_le_bytes().to_vec())]),
    ]
    .concat();
    let wthrs = [
        edid(b"WTHR", WTHR_CLEAR, "TestWeatherClear", &[]),
        edid(b"WTHR", WTHR_STORM, "TestWeatherStorm", &[]),
        edid(b"WTHR", WTHR_GATED, "TestWeatherGated", &[]),
    ]
    .concat();
    // CLMT_DEFAULT: 0x0000015F DefaultClimate, moon phase length 3 days (0x83).
    // CLMT_A: sunrise 06:00 (36), sunset 18:00 (108), moon phase length 4 days (0x84).
    // CLMT_B: sunrise 12:00 (72), sunset 16:00 (96), moon phase length 2 days (0x82);
    //         at GameHour=10, CLMT_A is daytime (0) while CLMT_B is nighttime (1).
    // CLMT_C: sunrise 06:00 (36), sunset 18:00 (108), moon phase length 8 days (0x88).
    let clmts = [
        edid(b"CLMT", CLMT_DEFAULT, "DefaultClimate", &[sub(b"TNAM", vec![30, 54, 96, 120, 0, 0x83])]),
        edid(b"CLMT", CLMT_A, "ClimateAlpha", &[sub(b"TNAM", vec![36, 42, 102, 108, 10, 0x84]), sub(b"WLST", wlst(&[(WTHR_CLEAR, 80, 0)]))]),
        edid(
            b"CLMT",
            CLMT_B,
            "ClimateBeta",
            &[sub(b"TNAM", vec![72, 78, 90, 96, 10, 0x82]), sub(b"WLST", wlst(&[(WTHR_STORM, 40, 0), (WTHR_GATED, 90, GLOB_GATE)]))],
        ),
        edid(b"CLMT", CLMT_C, "ClimateGamma", &[sub(b"TNAM", vec![36, 42, 102, 108, 10, 0x88]), sub(b"WLST", wlst(&[(WTHR_CLEAR, 50, 0)]))]),
    ]
    .concat();
    let imgs = [
        edid(b"IMGS", IMGS_A, "ImageSpaceAlpha", &[]),
        edid(b"IMGS", IMGS_B, "ImageSpaceBeta", &[]),
        edid(b"IMGS", IMGS_C, "ImageSpaceGamma", &[]),
        edid(b"IMGS", IMGS_CELL, "ImageSpaceCell", &[]),
    ]
    .concat();
    let stat = edid(b"STAT", STAT_DUMMY, "DummyStatic", &[]);

    let wrld_main = edid(b"WRLD", WRLD_MAIN, "MainWorld", &[sub(b"CNAM", u32s(&[CLMT_A])), sub(b"INAM", u32s(&[IMGS_A]))]);
    let pcell_main = edid(b"CELL", PCELL_MAIN, "", &[sub(b"DATA", vec![0])]);
    let ext_main = edid(b"CELL", EXT_MAIN, "MainExtCell", &[sub(b"DATA", vec![0]), sub(b"XCLC", u32s(&[0, 0]))]);

    let inherit_flags = (parent_use::CLIMATE | parent_use::IMAGE_SPACE).to_le_bytes().to_vec();
    let wrld_inherit = edid(
        b"WRLD",
        WRLD_CHILD_INHERIT,
        "ChildInheritWorld",
        &[sub(b"WNAM", u32s(&[WRLD_MAIN])), sub(b"PNAM", inherit_flags), sub(b"CNAM", u32s(&[CLMT_C])), sub(b"INAM", u32s(&[IMGS_C]))],
    );
    let pcell_inherit = edid(b"CELL", PCELL_INHERIT, "", &[sub(b"DATA", vec![0])]);
    let ext_inherit = edid(b"CELL", EXT_INHERIT, "InheritExtCell", &[sub(b"DATA", vec![0]), sub(b"XCLC", u32s(&[0, 0]))]);

    let wrld_own = edid(
        b"WRLD",
        WRLD_CHILD_OWN,
        "ChildOwnWorld",
        &[sub(b"WNAM", u32s(&[WRLD_MAIN])), sub(b"PNAM", 0u16.to_le_bytes().to_vec()), sub(b"CNAM", u32s(&[CLMT_C])), sub(b"INAM", u32s(&[IMGS_C]))],
    );
    let pcell_own = edid(b"CELL", PCELL_OWN, "", &[sub(b"DATA", vec![0])]);
    let ext_own = edid(b"CELL", EXT_OWN, "OwnExtCell", &[sub(b"DATA", vec![0]), sub(b"XCLC", u32s(&[0, 0]))]);

    let room = edid(b"CELL", ROOM, "InteriorRoom", &[sub(b"DATA", vec![1]), sub(b"XCIM", u32s(&[IMGS_CELL]))]);

    let worlds = [
        world_block(wrld_main, WRLD_MAIN, pcell_main, ext_main),
        world_block(wrld_inherit, WRLD_CHILD_INHERIT, pcell_inherit, ext_inherit),
        world_block(wrld_own, WRLD_CHILD_OWN, pcell_own, ext_own),
    ]
    .concat();

    [
        tes4(),
        top(b"GLOB", &globs),
        top(b"NPC_", &npcs),
        top(b"STAT", &stat),
        top(b"WTHR", &wthrs),
        top(b"CLMT", &clmts),
        top(b"IMGS", &imgs),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &room))),
        top(b"WRLD", &worlds),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "WorldClimateImg.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    enter(&mut g, EXT_MAIN);
    g
}

fn enter(g: &mut Game<'_>, cell: u32) {
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(cell));
    g.player_entered(Some(FormId(cell)));
}

fn q(g: &mut Game<'_>, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn num(g: &mut Game<'_>, expr: &str) -> f64 {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        v => panic!("{expr}: {v:?}"),
    }
}

/// `SetClimateTraitNumeric` validates `CLMT`, caps unsigned sun times at `1430` (10-min
/// slots `0..=143`), clamps moons to `0..=3`, and clamps phase length to `0..=63`
/// [observed: `w6d2_16_climate_traits_and_weather_add_remove`].
#[test]
fn set_climate_trait_numeric_bounds_and_clmt_validation() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "SetClimateTraitNumeric ClimateAlpha 0 25");
    assert_eq!(num(&mut g, "GetClimateTraitNumeric ClimateAlpha 0"), 20.0);
    q(&mut g, "SetClimateTraitNumeric ClimateAlpha 0 1500");
    assert_eq!(num(&mut g, "GetClimateTraitNumeric ClimateAlpha 0"), 1430.0);
    q(&mut g, "SetClimateTraitNumeric ClimateAlpha 0 -10");
    assert_eq!(num(&mut g, "GetClimateTraitNumeric ClimateAlpha 0"), 1430.0);
    q(&mut g, "SetClimateTraitNumeric ClimateAlpha 5 4");
    assert_eq!(num(&mut g, "GetClimateTraitNumeric ClimateAlpha 5"), 3.0);
    q(&mut g, "SetClimateTraitNumeric ClimateAlpha 6 64");
    assert_eq!(num(&mut g, "GetClimateTraitNumeric ClimateAlpha 6"), 63.0);
    // Non-CLMT form is ignored.
    q(&mut g, "SetClimateTraitNumeric TestStatic 0 300");
    assert_eq!(num(&mut g, "GetClimateTraitNumeric TestStatic 0"), 0.0);
}

#[test]
fn set_worldspace_climate_reaches_current_climate_weathers_night_moon_and_respects_precedence() {
    let f = fixture();
    let mut g = game(&f);

    // Authored baseline on MainWorld (CLMT_A): daytime at GameHour=10, moon phase = (4/4)%8 = 1.
    assert_eq!(g.worldspace_climate_override(FormId(WRLD_MAIN)), None);
    assert_eq!(g.worldspace_climate(FormId(WRLD_MAIN)), Some(FormId(CLMT_A)));
    assert_eq!(g.script_climate(), None);
    assert_eq!(g.current_climate(), Some(FormId(CLMT_A)));
    assert_eq!(num(&mut g, "GetWorldspaceClimate MainWorld"), f64::from(CLMT_A));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_A));
    assert_eq!(g.current_climate_default_weather(), Some(FormId(WTHR_CLEAR)));
    assert_eq!(num(&mut g, "IsNight"), 0.0);
    assert_eq!(num(&mut g, "GetMoonPhase"), 1.0);

    // SetWorldspaceClimate switches active climate, weather table, IsNight, and GetMoonPhase.
    q(&mut g, "SetWorldspaceClimate MainWorld ClimateBeta");
    assert_eq!(g.worldspace_climate_override(FormId(WRLD_MAIN)), Some(FormId(CLMT_B)));
    assert_eq!(g.worldspace_climate(FormId(WRLD_MAIN)), Some(FormId(CLMT_B)));
    assert_eq!(g.script_climate(), Some(FormId(CLMT_B)));
    assert_eq!(g.current_climate(), Some(FormId(CLMT_B)));
    assert_eq!(num(&mut g, "GetWorldspaceClimate MainWorld"), f64::from(CLMT_B));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_B));
    assert_eq!(g.current_climate_weathers().len(), 2);
    // WeatherGateGlob == 0, so WTHR_STORM (chance 40) wins over gated WTHR_GATED (chance 90).
    assert_eq!(g.current_climate_default_weather(), Some(FormId(WTHR_STORM)));
    g.world.set_global(FormId(GLOB_GATE), 1.0).unwrap();
    assert_eq!(g.current_climate_default_weather(), Some(FormId(WTHR_GATED)));
    // At GameHour=10, ClimateBeta sunrise is 12:00 so IsNight reads 1; moon phase = (4/2)%8 = 2.
    assert_eq!(num(&mut g, "IsNight"), 1.0);
    assert_eq!(num(&mut g, "GetMoonPhase"), 2.0);

    // Precedence: SetCurrentClimate overrides SetWorldspaceClimate in the same worldspace.
    assert_eq!(num(&mut g, "SetCurrentClimate ClimateGamma"), 0.0);
    assert_eq!(g.script_climate(), Some(FormId(CLMT_C)));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_C));
    assert_eq!(num(&mut g, "GetWorldspaceClimate MainWorld"), f64::from(CLMT_B));

    // Precedence: ForceClimate overrides both; clearing ForceClimate falls back to SetWorldspaceClimate.
    q(&mut g, "ForceClimate ClimateAlpha");
    assert_eq!(g.script_climate(), Some(FormId(CLMT_A)));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_A));
    q(&mut g, "ForceClimate");
    assert_eq!(g.script_climate(), Some(FormId(CLMT_B)));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_B));

    // Indoors: no current exterior climate and empty weather list, while the sky keeps
    // MainWorld's ClimateBeta for GetCurrentClimate, IsNight and GetMoonPhase (4.0 / 2 % 8
    // = 2) [observed: w4c_b3_03_jg6_actor_world_misc, GetMoonPhase returns the active moon
    // phase indoors rather than 0; w4h_07_moon_phase_days_climate, GetCurrentClimate gives
    // a climate there].
    enter(&mut g, ROOM);
    assert_eq!(g.script_climate(), None);
    assert_eq!(g.current_climate(), None);
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_B));
    assert_eq!(num(&mut g, "IsNight"), 1.0);
    assert!(g.current_climate_weathers().is_empty());
    assert_eq!(g.current_climate_default_weather(), None);
    assert_eq!(num(&mut g, "GetMoonPhase"), 2.0);
}

/// A script that lights a room by the hour reads the climate's sunrise and sunset
/// indoors: with no climate there every hour was past sunset, and the room kept its night
/// light all day.
#[test]
fn the_sky_has_a_climate_indoors_before_the_player_was_ever_outdoors() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    enter(&mut g, ROOM);
    assert_eq!(g.current_climate(), None);
    assert_eq!(g.sky_climate(), Some(FormId(CLMT_DEFAULT)));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(CLMT_DEFAULT));
    // DefaultClimate here: sunrise 05:00 to 09:00, sunset 16:00 to 20:00.
    assert_eq!(num(&mut g, "GetClimateTraitNumeric (GetCurrentClimate) 1"), 540.0);
    assert_eq!(num(&mut g, "GetClimateTraitNumeric (GetCurrentClimate) 2"), 960.0);
    // Day at 10, night at 2.
    assert_eq!(num(&mut g, "IsNight"), 0.0);
    g.world.set_global(FormId(GLOB_HOUR), 2.0).unwrap();
    assert_eq!(num(&mut g, "IsNight"), 1.0);

    // SetCurrentClimate's stays with the worldspace it was made in: another worldspace's
    // climate is the sky's in the room entered from there.
    enter(&mut g, EXT_MAIN);
    q(&mut g, "SetCurrentClimate ClimateGamma");
    enter(&mut g, ROOM);
    assert_eq!(g.sky_climate(), Some(FormId(CLMT_C)));
    enter(&mut g, EXT_INHERIT);
    q(&mut g, "SetWorldspaceClimate MainWorld ClimateBeta");
    enter(&mut g, ROOM);
    assert_eq!(g.sky_climate(), Some(FormId(CLMT_B)));
}

/// What the original does with a climate a script asks for indoors [observed: #11117, and the
/// older probe `w6d2_18_force_set_current_climate_and_isnight`, `aftSet=1`, `frc=0`, `clr=0`].
/// At 10 it is day in ClimateAlpha and ClimateGamma, night in ClimateBeta.
#[test]
fn a_climate_a_script_asks_for_indoors() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.world.set_global(FormId(GLOB_HOUR), 10.0).unwrap();
    let read = |g: &mut Game<'_>| (num(g, "GetCurrentClimate"), num(g, "IsNight"));
    let (alpha, beta, gamma) = (f64::from(CLMT_A), f64::from(CLMT_B), f64::from(CLMT_C));
    enter(&mut g, EXT_MAIN);
    enter(&mut g, ROOM);
    assert_eq!(read(&mut g), (alpha, 0.0), "the worldspace the player came from");

    // Set in the room: read back at once, IsNight stays with the one the player came in with.
    q(&mut g, "SetCurrentClimate ClimateBeta");
    assert_eq!(read(&mut g), (beta, 0.0), "aftSet");
    g.frame += 100;
    assert_eq!(read(&mut g), (beta, 0.0), "later too");
    enter(&mut g, EXT_MAIN);
    assert_eq!((g.script_climate(), read(&mut g)), (None, (alpha, 0.0)), "outside the worldspace's again");
    enter(&mut g, ROOM);
    assert_eq!(read(&mut g), (alpha, 0.0), "it does not wait in the room");

    // Forced in the room: nothing changes before the next cell change.
    q(&mut g, "ForceClimate ClimateBeta");
    assert_eq!(read(&mut g), (alpha, 0.0), "frc");
    g.frame += 100;
    assert_eq!(read(&mut g), (alpha, 0.0), "later too");
    enter(&mut g, EXT_MAIN);
    assert_eq!(read(&mut g), (beta, 1.0));

    // Forced outdoors it counts in the room at once, and on the way out again.
    enter(&mut g, ROOM);
    assert_eq!(read(&mut g), (beta, 1.0));
    q(&mut g, "ForceClimate");
    assert_ne!(read(&mut g).0, 0.0, "clr");
    enter(&mut g, EXT_MAIN);
    assert_eq!(read(&mut g), (alpha, 0.0));

    // Set outdoors, then another one set in the room.
    q(&mut g, "SetCurrentClimate ClimateGamma");
    enter(&mut g, ROOM);
    assert_eq!(read(&mut g).0, gamma);
    q(&mut g, "SetCurrentClimate ClimateBeta");
    assert_eq!(read(&mut g), (beta, 0.0));
}

#[test]
fn set_worldspace_imagespace_reaches_exterior_and_cell_precedence() {
    let f = fixture();
    let mut g = game(&f);

    assert_eq!(num(&mut g, "PlayerREF.GetParentWorldspace"), f64::from(WRLD_MAIN));
    // Authored baseline on MainWorld (IMGS_A).
    assert_eq!(g.worldspace_image_space_override(FormId(WRLD_MAIN)), None);
    assert_eq!(g.worldspace_image_space(FormId(WRLD_MAIN)), Some(FormId(IMGS_A)));
    assert_eq!(g.current_worldspace_image_space_override(), None);
    assert_eq!(g.current_worldspace_image_space(), Some(FormId(IMGS_A)));
    assert_eq!(g.current_image_space(), Some(FormId(IMGS_A)));
    assert_eq!(num(&mut g, "GetWorldspaceImagespace MainWorld"), f64::from(IMGS_A));

    // SetWorldspaceImagespace updates getter and exterior image-space consumers.
    q(&mut g, "SetWorldspaceImagespace MainWorld ImageSpaceBeta");
    assert_eq!(g.worldspace_image_space_override(FormId(WRLD_MAIN)), Some(FormId(IMGS_B)));
    assert_eq!(g.worldspace_image_space(FormId(WRLD_MAIN)), Some(FormId(IMGS_B)));
    assert_eq!(g.current_worldspace_image_space_override(), Some(FormId(IMGS_B)));
    assert_eq!(g.current_worldspace_image_space(), Some(FormId(IMGS_B)));
    assert_eq!(g.current_image_space(), Some(FormId(IMGS_B)));
    assert_eq!(num(&mut g, "GetWorldspaceImagespace MainWorld"), f64::from(IMGS_B));

    // Explicit SetCellImageSpace on an exterior cell takes precedence over worldspace image space.
    q(&mut g, "SetCellImageSpace MainExtCell ImageSpaceCell");
    assert_eq!(num(&mut g, "GetCellImageSpace MainExtCell"), f64::from(IMGS_CELL));
    assert_eq!(g.current_image_space(), Some(FormId(IMGS_CELL)));
    assert_eq!(g.current_worldspace_image_space(), Some(FormId(IMGS_B)));

    // Indoors: worldspace image space queries return None, cell XCIM / SetCellImageSpace drives current_image_space.
    enter(&mut g, ROOM);
    assert_eq!(num(&mut g, "PlayerREF.GetParentWorldspace"), 0.0);
    assert_eq!(g.current_worldspace_image_space_override(), None);
    assert_eq!(g.current_worldspace_image_space(), None);
    assert_eq!(num(&mut g, "GetCellImageSpace InteriorRoom"), f64::from(IMGS_CELL));
    assert_eq!(g.current_image_space(), Some(FormId(IMGS_CELL)));
    q(&mut g, "SetCellImageSpace InteriorRoom ImageSpaceGamma");
    assert_eq!(num(&mut g, "GetCellImageSpace InteriorRoom"), f64::from(IMGS_C));
    assert_eq!(g.current_image_space(), Some(FormId(IMGS_C)));
}

#[test]
fn child_worldspace_pnam_inheritance_and_invalid_input_controls() {
    let f = fixture();
    let mut g = game(&f);

    // ChildInheritWorld has PNAM CLIMATE | IMAGE_SPACE -> inherits MainWorld's authored and overridden values.
    assert_eq!(g.worldspace_climate(FormId(WRLD_CHILD_INHERIT)), Some(FormId(CLMT_A)));
    assert_eq!(g.worldspace_image_space(FormId(WRLD_CHILD_INHERIT)), Some(FormId(IMGS_A)));
    // ChildOwnWorld has PNAM = 0 -> keeps its own authored CLMT_C and IMGS_C.
    assert_eq!(g.worldspace_climate(FormId(WRLD_CHILD_OWN)), Some(FormId(CLMT_C)));
    assert_eq!(g.worldspace_image_space(FormId(WRLD_CHILD_OWN)), Some(FormId(IMGS_C)));

    // Parent overrides propagate to ChildInheritWorld but not ChildOwnWorld.
    q(&mut g, "SetWorldspaceClimate MainWorld ClimateBeta");
    q(&mut g, "SetWorldspaceImagespace MainWorld ImageSpaceBeta");
    assert_eq!(g.worldspace_climate_override(FormId(WRLD_CHILD_INHERIT)), Some(FormId(CLMT_B)));
    assert_eq!(g.worldspace_climate(FormId(WRLD_CHILD_INHERIT)), Some(FormId(CLMT_B)));
    assert_eq!(g.worldspace_image_space_override(FormId(WRLD_CHILD_INHERIT)), Some(FormId(IMGS_B)));
    assert_eq!(g.worldspace_image_space(FormId(WRLD_CHILD_INHERIT)), Some(FormId(IMGS_B)));

    enter(&mut g, EXT_INHERIT);
    assert_eq!(g.script_climate(), Some(FormId(CLMT_B)));
    assert_eq!(g.current_worldspace_image_space(), Some(FormId(IMGS_B)));

    enter(&mut g, EXT_OWN);
    assert_eq!(g.script_climate(), None);
    assert_eq!(g.current_climate(), Some(FormId(CLMT_C)));
    assert_eq!(g.current_worldspace_image_space(), Some(FormId(IMGS_C)));

    // Child's own override takes precedence over parent override without mutating parent.
    q(&mut g, "SetWorldspaceClimate ChildInheritWorld ClimateGamma");
    q(&mut g, "SetWorldspaceImagespace ChildInheritWorld ImageSpaceGamma");
    assert_eq!(g.worldspace_climate(FormId(WRLD_CHILD_INHERIT)), Some(FormId(CLMT_C)));
    assert_eq!(g.worldspace_image_space(FormId(WRLD_CHILD_INHERIT)), Some(FormId(IMGS_C)));
    assert_eq!(g.worldspace_climate(FormId(WRLD_MAIN)), Some(FormId(CLMT_B)));
    assert_eq!(g.worldspace_image_space(FormId(WRLD_MAIN)), Some(FormId(IMGS_B)));

    // Invalid and null inputs do not mutate existing overrides.
    q(&mut g, "SetWorldspaceClimate MainWorld 0");
    q(&mut g, "SetWorldspaceClimate MainWorld");
    q(&mut g, "SetWorldspaceClimate MainWorld ImageSpaceAlpha");
    q(&mut g, "SetWorldspaceClimate DummyStatic ClimateAlpha");
    assert_eq!(g.worldspace_climate(FormId(WRLD_MAIN)), Some(FormId(CLMT_B)));
    assert_eq!(g.worldspace_climate(FormId(STAT_DUMMY)), None);

    q(&mut g, "SetWorldspaceImagespace MainWorld 0");
    q(&mut g, "SetWorldspaceImagespace MainWorld");
    q(&mut g, "SetWorldspaceImagespace MainWorld ClimateAlpha");
    q(&mut g, "SetWorldspaceImagespace DummyStatic ImageSpaceAlpha");
    assert_eq!(g.worldspace_image_space(FormId(WRLD_MAIN)), Some(FormId(IMGS_B)));
    assert_eq!(g.worldspace_image_space(FormId(STAT_DUMMY)), None);
}

#[test]
fn get_moon_phase_indoors_uses_active_or_default_climate() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    // Start directly indoors without ever visiting an exterior worldspace:
    // `w4c_b3_03_jg6_actor_world_misc` observed `moon=1` indoors, while the
    // `GameDaysPassed = 5.0` / `DefaultClimate` (0x0000015F, phase length 3 ->
    // floor(5.0 / 3.0) % 8 = 1) derivation (see docs/spec-notes/ext-jg6.md).
    g.world.set_global(FormId(GLOB_DAYS), 5.0).unwrap();
    enter(&mut g, ROOM);
    assert_eq!(g.current_climate(), None);
    assert_eq!(num(&mut g, "GetMoonPhase"), 1.0);

    // Advancing GameDaysPassed indoors advances the moon phase.
    g.world.set_global(FormId(GLOB_DAYS), 6.0).unwrap();
    assert_eq!(num(&mut g, "GetMoonPhase"), 2.0);
    g.world.set_global(FormId(GLOB_DAYS), 12.0).unwrap();
    assert_eq!(num(&mut g, "GetMoonPhase"), 4.0);

    // ForceClimate indoors overrides the phase length (ClimateBeta = 2 -> floor(12/2)%8 = 6);
    // clearing ForceClimate falls back to DefaultClimate (phase length 3 -> 4).
    q(&mut g, "ForceClimate ClimateBeta");
    assert_eq!(num(&mut g, "GetMoonPhase"), 6.0);
    q(&mut g, "ForceClimate");
    assert_eq!(num(&mut g, "GetMoonPhase"), 4.0);

    // Visiting MainWorld (ClimateAlpha, phase length 4 -> floor(12/4)%8 = 3) and returning
    // indoors retains MainWorld's climate for GetMoonPhase.
    enter(&mut g, EXT_MAIN);
    assert_eq!(num(&mut g, "GetMoonPhase"), 3.0);
    enter(&mut g, ROOM);
    assert_eq!(g.current_climate(), None);
    assert_eq!(num(&mut g, "GetMoonPhase"), 3.0);
}

#[test]
fn record_fields_remaps_formids_from_override_plugin_master_table() {
    // Regression test: a patch plugin (index 3) whose master list puts `weathers.esp`
    // (load-order index 2) at master index 1 overrides WRLD.CNAM and CLMT.WLST using
    // plugin-local 0x01xxxxxx FormIDs. `RecordFields` must remap those FormIDs through
    // the winning plugin's master table so `GetCurrentClimate`, `GetClimateNthWeatherType`,
    // and `GetClimateNthWeatherGlobal` return load-order 0x02xxxxxx FormIDs.
    let hedr = [&1.34f32.to_le_bytes()[..], &10i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
    let plugin_with_masters = |masters: &[&str], body: &[u8]| -> Vec<u8> {
        let mut subs = vec![sub(b"HEDR", hedr.clone())];
        for m in masters {
            subs.push(sub(b"MAST", z(m)));
            subs.push(sub(b"DATA", 0u64.to_le_bytes().to_vec()));
        }
        [record(b"TES4", 0, 0, &subs), body.to_vec()].concat()
    };

    let base = Plugin::parse(&plugin_bytes(), "base.esm".into()).unwrap();
    let spacer = Plugin::parse(&plugin_with_masters(&["base.esm"], &[]), "spacer.esm".into()).unwrap();

    // Index 2: weathers.esp defines ModGate (0x01000B80 local -> 0x02000B80 global),
    // ModWeather (0x02000B60), and ModClimate (0x02000B50).
    let mod_glob_local = 0x0100_0B80u32;
    let mod_wthr_local = 0x0100_0B60u32;
    let mod_clmt_local = 0x0100_0B50u32;
    let weathers_body = [
        group(*b"GLOB", 0, &edid(b"GLOB", mod_glob_local, "ModWeatherGate", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 1.0f32.to_le_bytes().to_vec())])),
        group(*b"WTHR", 0, &edid(b"WTHR", mod_wthr_local, "ModWeather", &[])),
        group(*b"CLMT", 0, &edid(b"CLMT", mod_clmt_local, "ModClimate", &[sub(b"WLST", wlst(&[(mod_wthr_local, 50, mod_glob_local)])), sub(b"TNAM", vec![36, 48, 108, 120, 0, 0x83])])),
    ]
    .concat();
    let weathers = Plugin::parse(&plugin_with_masters(&["base.esm"], &weathers_body), "weathers.esp".into()).unwrap();

    // Index 3: patch.esp has masters [0: base.esm, 1: weathers.esp], so references to
    // weathers.esp use 0x01xxxxxx locally while the load-order FormIDs are 0x02xxxxxx.
    let patch_body = [
        group(*b"CLMT", 0, &edid(b"CLMT", mod_clmt_local, "ModClimate", &[sub(b"WLST", wlst(&[(mod_wthr_local, 50, mod_glob_local)])), sub(b"TNAM", vec![36, 48, 108, 120, 0, 0x83])])),
        group(*b"WRLD", 0, &edid(b"WRLD", WRLD_MAIN, "MainWorld", &[sub(b"CNAM", mod_clmt_local.to_le_bytes().to_vec()), sub(b"INAM", IMGS_A.to_le_bytes().to_vec())])),
    ]
    .concat();
    let patch = Plugin::parse(&plugin_with_masters(&["base.esm", "weathers.esp"], &patch_body), "patch.esp".into()).unwrap();

    let plugins = [base, spacer, weathers, patch];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    enter(&mut g, EXT_MAIN);

    let mod_clmt_global = 0x0200_0B50u32;
    let mod_wthr_global = 0x0200_0B60u32;
    let mod_glob_global = 0x0200_0B80u32;
    assert_eq!(g.current_climate(), Some(FormId(mod_clmt_global)));
    assert_eq!(num(&mut g, "GetCurrentClimate"), f64::from(mod_clmt_global));
    assert_eq!(num(&mut g, "GetClimateNthWeatherType ModClimate 0"), f64::from(mod_wthr_global));
    assert_eq!(num(&mut g, "GetClimateNthWeatherGlobal ModClimate 0"), f64::from(mod_glob_global));
}

#[test]
fn refresh_current_climate_bumps_generation_and_overlays_session_climate_edits() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    enter(&mut g, EXT_MAIN);
    assert_eq!(g.current_climate(), Some(FormId(CLMT_A)));
    assert_eq!(g.climate_refresh_gen(), 0);

    // Edit climate traits, textures, model, and weather table in session.
    q(
        &mut g,
        concat!(
            "SetClimateTraitNumeric ClimateAlpha 0 300\n",
            "SetClimateTraitNumeric ClimateAlpha 1 420\n",
            "SetClimateTraitNumeric ClimateAlpha 2 1080\n",
            "SetClimateTraitNumeric ClimateAlpha 3 1200\n",
            "SetClimateTraitNumeric ClimateAlpha 4 77\n",
            "SetClimateTraitNumeric ClimateAlpha 5 3\n",
            "SetClimateTraitNumeric ClimateAlpha 6 5\n",
            "SetClimateSunTexture ClimateAlpha \"sky\\custom_sun.dds\"\n",
            "SetClimateSunGlareTexture ClimateAlpha \"sky\\custom_glare.dds\"\n",
            "SetClimateNightSkyModel ClimateAlpha \"sky\\custom_stars.nif\"\n",
            "ClimateAddWeatherType ClimateAlpha TestWeatherStorm 90",
        ),
    );

    // RefreshCurrentClimate returns 0, preserves GetCurrentClimate, and increments generation.
    assert_eq!(num(&mut g, "RefreshCurrentClimate"), 0.0);
    assert_eq!(g.current_climate(), Some(FormId(CLMT_A)));
    assert_eq!(g.climate_refresh_gen(), 1);
    assert_eq!(num(&mut g, "RefreshCurrentClimate"), 0.0);
    assert_eq!(g.climate_refresh_gen(), 2);

    // session_climate_data overlays all session edits onto an authored fnv_world::sky::Climate.
    let authored = fnv_world::sky::Climate {
        form_id: CLMT_A,
        edid: Some("ClimateAlpha".into()),
        weathers: vec![fnv_world::sky::WeatherChoice { weather: WTHR_CLEAR, chance: 100, global: None }],
        sun_texture: Some("sky\\orig_sun.dds".into()),
        sun_glare_texture: Some("sky\\orig_glare.dds".into()),
        sunrise: (6.0, 8.0),
        sunset: (18.0, 20.0),
        model: Some("sky\\orig_stars.nif".into()),
        moons: 0xC4,
        volatility: 0,
    };
    let effective = g.session_climate_data(FormId(CLMT_A), authored);
    assert_eq!(effective.sunrise, (5.0, 7.0));
    assert_eq!(effective.sunset, (18.0, 20.0));
    assert_eq!(effective.volatility, 77);
    assert_eq!(effective.moons, (3 << 6) | 5);
    assert_eq!(effective.sun_texture.as_deref(), Some("sky\\custom_sun.dds"));
    assert_eq!(effective.sun_glare_texture.as_deref(), Some("sky\\custom_glare.dds"));
    assert_eq!(effective.model.as_deref(), Some("sky\\custom_stars.nif"));
    assert!(effective.weathers.iter().any(|w| w.weather == WTHR_STORM && w.chance == 90));

    // Indoors: RefreshCurrentClimate still returns 0 and increments generation harmlessly.
    enter(&mut g, ROOM);
    assert_eq!(g.current_climate(), None);
    assert_eq!(num(&mut g, "RefreshCurrentClimate"), 0.0);
    assert_eq!(g.climate_refresh_gen(), 3);
}

#[test]
fn climate_refresh_generation_survives_session_transfer() {
    let f = fixture();
    let mut startup = game(&f);
    startup.other.jip12.climate_refresh_gen = 7;
    let mut loaded = game(&f);
    assert_eq!(loaded.other.jip12.climate_refresh_gen, 0);
    loaded.put_session(startup.take_session());
    assert_eq!(loaded.other.jip12.climate_refresh_gen, 7);
}

/// #10387: a plugin's climate, weathers, globals and image spaces come back in the load
/// order's numbers wherever the plugin stands, though its own numbering stays the same. The
/// second load order puts another plugin before it, as in the report.
#[test]
fn climate_and_image_space_functions_give_load_order_forms_wherever_the_plugin_stands() {
    let hedr = [&1.34f32.to_le_bytes()[..], &10i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
    let plugin = |name: &str, body: &[u8]| {
        let head = record(b"TES4", 0, 0, &[sub(b"HEDR", hedr.clone()), sub(b"MAST", z("base.esm")), sub(b"DATA", 0u64.to_le_bytes().to_vec())]);
        Plugin::parse(&[head, body.to_vec()].concat(), name.into()).unwrap()
    };
    // The plugin's own forms, by their numbers in its file.
    let own = |id: u32| 0x0100_0000 | id;
    let (glob, wthr, clmt, imgs) = (0xB80, 0xB60, 0xB50, 0xB70);
    let body = [
        group(*b"GLOB", 0, &edid(b"GLOB", own(glob), "SkyGate", &[sub(b"FNAM", vec![b'f']), sub(b"FLTV", 1.0f32.to_le_bytes().to_vec())])),
        group(*b"WTHR", 0, &edid(b"WTHR", own(wthr), "SkyWeather", &[])),
        group(*b"IMGS", 0, &edid(b"IMGS", own(imgs), "SkyImageSpace", &[])),
        group(*b"CLMT", 0, &edid(b"CLMT", own(clmt), "SkyClimate", &[sub(b"WLST", wlst(&[(WTHR_CLEAR, 10, 0), (own(wthr), 50, own(glob))])), sub(b"TNAM", vec![36, 48, 108, 120, 0, 0x83])])),
        group(*b"WRLD", 0, &edid(b"WRLD", WRLD_MAIN, "MainWorld", &[sub(b"CNAM", u32s(&[own(clmt)])), sub(b"INAM", u32s(&[own(imgs)]))])),
    ]
    .concat();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let functions = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let catalogue: Json = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
    for before in [0u32, 1] {
        let mut plugins = vec![Plugin::parse(&plugin_bytes(), "base.esm".into()).unwrap()];
        plugins.extend((0..before).map(|k| plugin(&format!("other{k}.esm"), &[])));
        plugins.push(plugin("sky.esp", &body));
        let lo = LoadOrder::new(&plugins).unwrap();
        let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
        let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
        let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
        enter(&mut g, EXT_MAIN);
        for (expr, want) in [
            ("GetCurrentClimate", clmt),
            ("GetWorldspaceClimate MainWorld", clmt),
            ("GetWorldspaceImagespace MainWorld", imgs),
            ("GetClimateNthWeatherType SkyClimate 1", wthr),
            ("GetClimateNthWeatherGlobal SkyClimate 1", glob),
        ] {
            assert_eq!(num(&mut g, expr), f64::from((before + 1) << 24 | want), "{expr}, {before} plugin(s) before it");
        }
        assert_eq!(num(&mut g, "GetClimateNthWeatherType SkyClimate 0"), f64::from(WTHR_CLEAR), "a master's own form");
        // The report's script guard: the climate is the named one.
        let same = "Begin Function {}\nif GetCurrentClimate == SkyClimate\nSetFunctionValue 1\nendif\nEnd\n";
        assert_eq!(g.run_query(same, RunCtx::default()).unwrap(), XVal::Num(1.0));
    }
}
