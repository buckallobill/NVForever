//! Visual and tonemapping presets (#4690; docs/design/tonemapping-presets.md): shareable,
//! ENB-style looks for the main view laid on the world camera's tonemapping pass
//! ([`ColorGrading`] and, under linear-light tonemapping, [`Tonemapping`]), bloom/halation
//! (`post.rs`), and post/lens effects (`imagespace.rs`). An optional improvement over the
//! original, not the original game's behaviour [design].
//!
//! - **Default** is built in and carries Bevy's default grading, the rendering mode's own
//!   curve, neutral bloom/sharpening multipliers (`1.0` / `0.0`), and zero post effects, so
//!   vanilla, Enhanced, Physical lighting, and HDR output are unchanged to the bit.
//! - Additional built-in opt-in presets (`AgX Neutral`, `Mojave Filmic`, `Mojave Clarity`,
//!   `Desert Noir`) sit beside Default as opt-in choices on the `tonemap-preset` row and
//!   are never active by default.
//! - User presets are shareable TOML files (`format = 1`; 0.9.0's flat tonemapping files
//!   still load, except one named like a newer built-in) in `<NVForever home>\Tonemapping\` (read at the start;
//!   [`TonePreset::from_toml`]). Editing the active file on disk reloads it live without a
//!   restart (`watch_active_preset`), and **Toggle Visual Preset** (Controls > Additional
//!   Features, unbound by default) compares the active preset against Default live.
//! - The eye adaptation still applies: Bevy's auto exposure adds its exposure to the grading's
//!   [documented: engine/vendor/bevy_post_process/src/auto_exposure/auto_exposure.wesl,
//!   `view.color_grading.exposure += exposure`].

use crate::fly::FlyCam;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::view::{ColorGrading, ColorGradingSection};
use nvf_play::bindings::{Bindings, Control, ControlInput};
use nvf_play::settings::{add_choice_list, ChoiceList, Setting};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The built-in default preset's name; a file of this name is left out.
pub const DEFAULT_NAME: &str = "Default";
/// Built-in opt-in preset: Bevy's AgX curve with neutral grading [design].
pub const AGX_NEUTRAL_NAME: &str = "AgX Neutral";
/// Built-in opt-in preset: AgX curve with warm golden Mojave highlight roll-off, dusty
/// desert shadow warmth, and subtle solar halation [design].
pub const MOJAVE_FILMIC_NAME: &str = "Mojave Filmic";
/// Built-in opt-in preset: crisp, cooler, lower-haze AgX desert daylight look with light
/// sharpening and restrained bloom [design, #7524].
pub const MOJAVE_CLARITY_NAME: &str = "Mojave Clarity";
/// Built-in opt-in preset: moody desaturated Blender Filmic western look with subtle lens
/// vignette, fine film grain, and atmospheric depth [design, #7524].
pub const DESERT_NOIR_NAME: &str = "Desert Noir";
/// All built-in preset names in settings-list order.
const BUILTIN_NAMES: [&str; 5] = [DEFAULT_NAME, AGX_NEUTRAL_NAME, MOJAVE_FILMIC_NAME, MOJAVE_CLARITY_NAME, DESERT_NOIR_NAME];
/// The file format this build reads and writes.
pub const FORMAT: i64 = 1;
/// Soft character caps for optional metadata strings [design].
pub const AUTHOR_MAX_CHARS: usize = 120;
pub const DESCRIPTION_MAX_CHARS: usize = 400;
/// The ranges of the values (docs/design/tonemapping-presets.md) [design].
pub const EXPOSURE_RANGE: (f32, f32) = (-3.0, 3.0);
pub const CONTRAST_RANGE: (f32, f32) = (0.5, 1.5);
pub const HIGHLIGHTS_RANGE: (f32, f32) = (0.0, 1.0);
pub const TEMPERATURE_RANGE: (f32, f32) = (-0.5, 0.5);
pub const TINT_RANGE: (f32, f32) = (-0.5, 0.5);
pub const POST_SATURATION_RANGE: (f32, f32) = (0.0, 2.0);
pub const SECTION_SATURATION_RANGE: (f32, f32) = (0.0, 2.0);
pub const SECTION_GAMMA_RANGE: (f32, f32) = (0.5, 2.0);
pub const SECTION_GAIN_RANGE: (f32, f32) = (0.25, 2.0);
pub const SECTION_LIFT_RANGE: (f32, f32) = (-0.25, 0.25);
pub const BLOOM_INTENSITY_RANGE: (f32, f32) = (0.0, 3.0);
pub const BLOOM_THRESHOLD_RANGE: (f32, f32) = (-0.5, 1.0);
pub const BLOOM_HALATION_RANGE: (f32, f32) = (0.0, 0.7);
pub const SHARPENING_RANGE: (f32, f32) = (0.0, 2.0);
pub const WARMTH_RANGE: (f32, f32) = (-1.0, 1.0);
pub const VIGNETTE_RANGE: (f32, f32) = (0.0, 1.0);
pub const FILM_GRAIN_RANGE: (f32, f32) = (0.0, 1.0);
pub const LIGHTING_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const AO_SCALE_RANGE: (f32, f32) = (0.0, 2.0);
pub const ADAPT_EV_BIAS_RANGE: (f32, f32) = (-2.0, 2.0);
pub const ADAPT_SPEED_RANGE: (f32, f32) = (0.1, 4.0);
pub const FOG_DENSITY_RANGE: (f32, f32) = (0.0, 3.0);
pub const HAZE_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
pub const SKY_SATURATION_RANGE: (f32, f32) = (0.0, 2.0);
pub const SHAFTS_SCALE_RANGE: (f32, f32) = (0.0, 3.0);
/// Sun elevation boundaries (degrees) for smooth ENB-style night / sunset / day lighting
/// blending: <= -6° is full night, -6°..+4° blends night into sunrise/sunset, +4°..+18°
/// blends sunrise/sunset into full day [design].
pub const NIGHT_TO_SUNSET_LO_DEG: f32 = -6.0;
pub const NIGHT_TO_SUNSET_HI_DEG: f32 = 4.0;
pub const SUNSET_TO_DAY_HI_DEG: f32 = 18.0;
/// How far the highlight roll-off lowers the highlights' gain at its most [design].
pub const HIGHLIGHTS_GAIN_DROP: f32 = 0.5;
/// Interval in real seconds between metadata checks for live reload of the active user
/// preset file (zero work when Default or a built-in preset is active) [design].
const HOT_RELOAD_POLL_SECS: f32 = 0.5;

/// Optional tonemapper curve override carried by a preset [design].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresetCurve {
    /// Keep the rendering mode's own curve (display clip in display-value mode, Tony McMapface
    /// under Physical lighting).
    #[default]
    Default,
    /// Bevy's Tony McMapface 3D LUT (active under Physical lighting or `NVF_TONEMAP=tony`).
    TonyMcMapface,
    /// Bevy's vendored AgX 3D LUT (`AgX-default_contrast.ktx2`) [documented:
    /// engine/vendor/bevy_core_pipeline/src/tonemapping/mod.rs, `TonemappingLuts`].
    AgX,
    /// Bevy's vendored Blender Filmic 3D LUT (`Blender_-11_12.ktx2`) [documented:
    /// engine/vendor/bevy_core_pipeline/src/tonemapping/mod.rs, `TonemappingLuts`].
    BlenderFilmic,
}

impl PresetCurve {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::TonyMcMapface => "tony_mc_mapface",
            Self::AgX => "agx",
            Self::BlenderFilmic => "blender_filmic",
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "default" => Ok(Self::Default),
            "tony_mc_mapface" | "tonymcmapface" => Ok(Self::TonyMcMapface),
            "agx" => Ok(Self::AgX),
            "blender_filmic" | "blenderfilmic" => Ok(Self::BlenderFilmic),
            other => Err(format!("unknown curve {other:?} (expected default, tony_mc_mapface, agx, or blender_filmic)")),
        }
    }

    /// Bevy's [`Tonemapping`] component for the world camera.
    ///
    /// When `linear_tonemap` is false (display-value mode, where `lights.rs` patches
    /// `TONEMAP_METHOD_TONY_MC_MAPFACE` to `GAME_CLIP` in SDR or `GAME_HDR` in HDR), the
    /// camera stays on `Tonemapping::TonyMcMapface` so display-encoded frames are never
    /// double-curved by a linear-HDR 3D LUT and `GAME_HDR`'s >1.0 headroom stays intact.
    pub fn effective_bevy(self, linear_tonemap: bool) -> Tonemapping {
        if !linear_tonemap {
            return Tonemapping::TonyMcMapface;
        }
        match self {
            Self::Default | Self::TonyMcMapface => Tonemapping::TonyMcMapface,
            Self::AgX => Tonemapping::AgX,
            Self::BlenderFilmic => Tonemapping::BlenderFilmic,
        }
    }

    /// Whether this curve override is held on the mode's own display clip because
    /// linear-light tonemapping is not active.
    pub fn held_by_display_mode(self, linear_tonemap: bool) -> bool {
        !linear_tonemap && self != Self::Default
    }
}

/// Optional per-section grading controls (`[grade.shadows]`, `[grade.midtones]`,
/// `[grade.highlights]`) laid on Bevy's [`ColorGradingSection`] [design].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionGrading {
    pub saturation: f32,
    pub gamma: f32,
    pub gain: f32,
    pub lift: f32,
}

impl Default for SectionGrading {
    fn default() -> Self {
        Self { saturation: 1.0, gamma: 1.0, gain: 1.0, lift: 0.0 }
    }
}

impl SectionGrading {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    fn apply_to(self, section: &mut ColorGradingSection, contrast: f32, gain_scale: f32) {
        section.saturation = self.saturation;
        section.contrast = contrast;
        section.gamma = self.gamma;
        section.gain = self.gain * gain_scale;
        section.lift = self.lift;
    }

    fn from_toml_table(table: &toml::Table, prefix: &str) -> Result<Self, String> {
        let d = Self::default();
        let val = |key: &str, default: f32, (lo, hi): (f32, f32)| -> Result<f32, String> {
            parse_clamped_f32(table.get(key), &format!("{prefix}.{key}"), default, (lo, hi))
        };
        Ok(Self {
            saturation: val("saturation", d.saturation, SECTION_SATURATION_RANGE)?,
            gamma: val("gamma", d.gamma, SECTION_GAMMA_RANGE)?,
            gain: val("gain", d.gain, SECTION_GAIN_RANGE)?,
            lift: val("lift", d.lift, SECTION_LIFT_RANGE)?,
        })
    }

    fn append_toml(self, out: &mut String, header: &str) {
        if self.is_default() {
            return;
        }
        let d = Self::default();
        out.push_str(&format!("\n[{header}]\n"));
        if self.saturation != d.saturation {
            out.push_str(&format!("saturation = {:?}\n", self.saturation));
        }
        if self.gamma != d.gamma {
            out.push_str(&format!("gamma = {:?}\n", self.gamma));
        }
        if self.gain != d.gain {
            out.push_str(&format!("gain = {:?}\n", self.gain));
        }
        if self.lift != d.lift {
            out.push_str(&format!("lift = {:?}\n", self.lift));
        }
    }
}

/// Optional bloom and halation controls (`[bloom]`) laid on `post.rs` [design].
/// All defaults (`intensity = 1.0, threshold = 0.0, halation = 0.0`) are exact no-ops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BloomPreset {
    /// Multiplier on active HDR light glow and enhanced bloom strength (0..=3; 1 = unchanged).
    pub intensity: f32,
    /// Additive offset on the enhanced bloom's threshold (-0.5..=1.0; 0 = unchanged).
    pub threshold: f32,
    /// Low-frequency boost added to HDR light glow for wider halation (0..=0.7; 0 = unchanged).
    pub halation: f32,
}

impl Default for BloomPreset {
    fn default() -> Self {
        Self { intensity: 1.0, threshold: 0.0, halation: 0.0 }
    }
}

impl BloomPreset {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    fn from_toml_table(table: &toml::Table) -> Result<Self, String> {
        let d = Self::default();
        Ok(Self {
            intensity: parse_clamped_f32(table.get("intensity"), "bloom.intensity", d.intensity, BLOOM_INTENSITY_RANGE)?,
            threshold: parse_clamped_f32(table.get("threshold"), "bloom.threshold", d.threshold, BLOOM_THRESHOLD_RANGE)?,
            halation: parse_clamped_f32(table.get("halation"), "bloom.halation", d.halation, BLOOM_HALATION_RANGE)?,
        })
    }

    fn append_toml(self, out: &mut String) {
        if self.is_default() {
            return;
        }
        let d = Self::default();
        out.push_str("\n[bloom]\n");
        if self.intensity != d.intensity {
            out.push_str(&format!("intensity = {:?}\n", self.intensity));
        }
        if self.threshold != d.threshold {
            out.push_str(&format!("threshold = {:?}\n", self.threshold));
        }
        if self.halation != d.halation {
            out.push_str(&format!("halation = {:?}\n", self.halation));
        }
    }
}

/// Optional post / lens controls (`[post]`) laid on `post.rs` (sharpening) and
/// `imagespace.rs` (`imagespace.wesl::photo_look`) [design].
/// All defaults (`sharpening = 1.0, warmth = 0.0, vignette = 0.0, film_grain = 0.0`) are
/// exact no-ops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostPreset {
    /// Multiplier on active CAS sharpening strength (0..=2; 1 = unchanged; skipped under FSR RCAS).
    pub sharpening: f32,
    /// Post-grade warmth (-1 cool blue to +1 warm orange; 0 = unchanged).
    pub warmth: f32,
    /// Edge darkening towards the corners (0..=1; 0 = off).
    pub vignette: f32,
    /// Animated fine film grain (0..=1; 0 = off).
    pub film_grain: f32,
}

impl Default for PostPreset {
    fn default() -> Self {
        Self { sharpening: 1.0, warmth: 0.0, vignette: 0.0, film_grain: 0.0 }
    }
}

impl PostPreset {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    /// The `[warmth, vignette, film_grain]` triple layered into `ImageSpaceGrade.photo`.
    pub fn finish(self) -> [f32; 3] {
        [self.warmth, self.vignette, self.film_grain]
    }

    fn from_toml_table(table: &toml::Table) -> Result<Self, String> {
        let d = Self::default();
        Ok(Self {
            sharpening: parse_clamped_f32(table.get("sharpening"), "post.sharpening", d.sharpening, SHARPENING_RANGE)?,
            warmth: parse_clamped_f32(table.get("warmth"), "post.warmth", d.warmth, WARMTH_RANGE)?,
            vignette: parse_clamped_f32(table.get("vignette"), "post.vignette", d.vignette, VIGNETTE_RANGE)?,
            film_grain: parse_clamped_f32(table.get("film_grain"), "post.film_grain", d.film_grain, FILM_GRAIN_RANGE)?,
        })
    }

    fn append_toml(self, out: &mut String) {
        if self.is_default() {
            return;
        }
        let d = Self::default();
        out.push_str("\n[post]\n");
        if self.sharpening != d.sharpening {
            out.push_str(&format!("sharpening = {:?}\n", self.sharpening));
        }
        if self.warmth != d.warmth {
            out.push_str(&format!("warmth = {:?}\n", self.warmth));
        }
        if self.vignette != d.vignette {
            out.push_str(&format!("vignette = {:?}\n", self.vignette));
        }
        if self.film_grain != d.film_grain {
            out.push_str(&format!("film_grain = {:?}\n", self.film_grain));
        }
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smooth partition-of-unity weights `(day, sunset, night)` for an exterior sun elevation
/// in degrees [design]. Non-finite inputs fall back to `(1.0, 0.0, 0.0)`.
pub fn day_sunset_night_weights(sun_elevation_deg: f32) -> (f32, f32, f32) {
    if !sun_elevation_deg.is_finite() {
        return (1.0, 0.0, 0.0);
    }
    let night = 1.0 - smoothstep(NIGHT_TO_SUNSET_LO_DEG, NIGHT_TO_SUNSET_HI_DEG, sun_elevation_deg);
    let day = smoothstep(NIGHT_TO_SUNSET_HI_DEG, SUNSET_TO_DAY_HI_DEG, sun_elevation_deg);
    let sunset = (1.0 - night - day).max(0.0);
    (day, sunset, night)
}

/// Direct, sky, ambient, and ambient-occlusion multipliers for one period (exterior day,
/// sunrise/sunset, night, or interior) [design]. All defaults (`1.0`) are exact no-ops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightingSlot {
    /// Direct sun/moon (or interior directional) illuminance multiplier (0..=3; 1 = unchanged).
    pub sun: f32,
    /// Sky dome brightness & exterior physical IBL multiplier (0..=3; 1 = unchanged).
    pub sky: f32,
    /// Ambient light & physical IBL multiplier (0..=3; 1 = unchanged).
    pub ambient: f32,
    /// Ambient occlusion strength multiplier (0..=2; 1 = unchanged; respects AO off switch).
    pub ao: f32,
}

impl Default for LightingSlot {
    fn default() -> Self {
        Self { sun: 1.0, sky: 1.0, ambient: 1.0, ao: 1.0 }
    }
}

impl LightingSlot {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    fn from_toml_table(table: &toml::Table, prefix: &str, base: Self) -> Result<Self, String> {
        Ok(Self {
            sun: parse_clamped_f32(table.get("sun"), &format!("{prefix}.sun"), base.sun, LIGHTING_SCALE_RANGE)?,
            sky: parse_clamped_f32(table.get("sky"), &format!("{prefix}.sky"), base.sky, LIGHTING_SCALE_RANGE)?,
            ambient: parse_clamped_f32(table.get("ambient"), &format!("{prefix}.ambient"), base.ambient, LIGHTING_SCALE_RANGE)?,
            ao: parse_clamped_f32(table.get("ao"), &format!("{prefix}.ao"), base.ao, AO_SCALE_RANGE)?,
        })
    }

    fn append_toml(self, out: &mut String, header: &str) {
        if self.is_default() {
            return;
        }
        let d = Self::default();
        out.push_str(&format!("\n[{header}]\n"));
        if self.sun != d.sun {
            out.push_str(&format!("sun = {:?}\n", self.sun));
        }
        if self.sky != d.sky {
            out.push_str(&format!("sky = {:?}\n", self.sky));
        }
        if self.ambient != d.ambient {
            out.push_str(&format!("ambient = {:?}\n", self.ambient));
        }
        if self.ao != d.ao {
            out.push_str(&format!("ao = {:?}\n", self.ao));
        }
    }
}

/// Time-of-day and interior/exterior lighting multipliers (`[lighting]`,
/// `[lighting.exterior.day]`, `[lighting.exterior.sunset]`, `[lighting.exterior.night]`,
/// `[lighting.interior]`) [design].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightingPreset {
    pub day: LightingSlot,
    pub sunset: LightingSlot,
    pub night: LightingSlot,
    pub interior: LightingSlot,
}

impl LightingPreset {
    pub fn is_default(self) -> bool {
        self.day.is_default() && self.sunset.is_default() && self.night.is_default() && self.interior.is_default()
    }

    /// Resolve active multipliers for the current scene (`interior`, `sun_elevation_deg`).
    /// Returns exact `LightingSlot::default()` when neutral so `Default` is bit-identical.
    pub fn resolve(self, interior: bool, sun_elevation_deg: f32) -> LightingSlot {
        if self.is_default() {
            return LightingSlot::default();
        }
        if interior {
            return self.interior;
        }
        if self.day == self.sunset && self.sunset == self.night {
            return self.day;
        }
        let (w_day, w_sunset, w_night) = day_sunset_night_weights(sun_elevation_deg);
        let mix3 = |a: f32, b: f32, c: f32| {
            if a == b && b == c {
                a
            } else {
                a * w_day + b * w_sunset + c * w_night
            }
        };
        LightingSlot {
            sun: mix3(self.day.sun, self.sunset.sun, self.night.sun),
            sky: mix3(self.day.sky, self.sunset.sky, self.night.sky),
            ambient: mix3(self.day.ambient, self.sunset.ambient, self.night.ambient),
            ao: mix3(self.day.ao, self.sunset.ao, self.night.ao),
        }
    }

    fn from_toml_table(table: &toml::Table) -> Result<Self, String> {
        let base = LightingSlot::from_toml_table(table, "lighting", LightingSlot::default())?;
        let ext_table = match table.get("exterior") {
            None => None,
            Some(toml::Value::Table(t)) => Some(t),
            Some(_) => return Err("lighting.exterior is not a table".into()),
        };
        let ext_base = match ext_table {
            Some(t) => LightingSlot::from_toml_table(t, "lighting.exterior", base)?,
            None => base,
        };
        let ext_slot = |key: &str| -> Result<LightingSlot, String> {
            let Some(et) = ext_table else { return Ok(ext_base) };
            match et.get(key) {
                None => Ok(ext_base),
                Some(toml::Value::Table(t)) => LightingSlot::from_toml_table(t, &format!("lighting.exterior.{key}"), ext_base),
                Some(_) => Err(format!("lighting.exterior.{key} is not a table")),
            }
        };
        let interior = match table.get("interior") {
            None => base,
            Some(toml::Value::Table(t)) => LightingSlot::from_toml_table(t, "lighting.interior", base)?,
            Some(_) => return Err("lighting.interior is not a table".into()),
        };
        Ok(Self { day: ext_slot("day")?, sunset: ext_slot("sunset")?, night: ext_slot("night")?, interior })
    }

    fn append_toml(self, out: &mut String) {
        self.day.append_toml(out, "lighting.exterior.day");
        self.sunset.append_toml(out, "lighting.exterior.sunset");
        self.night.append_toml(out, "lighting.exterior.night");
        self.interior.append_toml(out, "lighting.interior");
    }
}

/// Optional eye-adaptation controls (`[adaptation]`) laid on `eye_adapt.rs` [design].
/// Defaults (`ev_bias = 0.0, speed = 1.0`) are exact no-ops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdaptationPreset {
    /// EV bias added to the eye-adaptation target luminance (-2..=2 EV; 0 = unchanged).
    pub ev_bias: f32,
    /// Multiplier on eye-adaptation speed (0.1..=4; 1 = unchanged).
    pub speed: f32,
}

impl Default for AdaptationPreset {
    fn default() -> Self {
        Self { ev_bias: 0.0, speed: 1.0 }
    }
}

impl AdaptationPreset {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    fn from_toml_table(table: &toml::Table) -> Result<Self, String> {
        let d = Self::default();
        Ok(Self {
            ev_bias: parse_clamped_f32(table.get("ev_bias"), "adaptation.ev_bias", d.ev_bias, ADAPT_EV_BIAS_RANGE)?,
            speed: parse_clamped_f32(table.get("speed"), "adaptation.speed", d.speed, ADAPT_SPEED_RANGE)?,
        })
    }

    fn append_toml(self, out: &mut String) {
        if self.is_default() {
            return;
        }
        let d = Self::default();
        out.push_str("\n[adaptation]\n");
        if self.ev_bias != d.ev_bias {
            out.push_str(&format!("ev_bias = {:?}\n", self.ev_bias));
        }
        if self.speed != d.speed {
            out.push_str(&format!("speed = {:?}\n", self.speed));
        }
    }
}

/// Optional atmosphere controls (`[atmosphere]`) laid on `sky.rs`, `haze.rs`, `shafts.rs`,
/// and `medium_air_light.rs` [design]. All defaults (`1.0`) are exact no-ops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmospherePreset {
    /// Fog density multiplier (0..=3; 0 clears fog, 1 unchanged, >1 brings fog closer).
    pub fog_density: f32,
    /// Desert haze density multiplier (0..=3; 1 unchanged; respects Desert haze switch).
    pub haze: f32,
    /// Sky dome saturation multiplier (0..=2; 1 unchanged; outdoors).
    pub sky_saturation: f32,
    /// Light shafts and volumetric light strength multiplier (0..=3; 1 unchanged; respects switches).
    pub shafts: f32,
}

impl Default for AtmospherePreset {
    fn default() -> Self {
        Self { fog_density: 1.0, haze: 1.0, sky_saturation: 1.0, shafts: 1.0 }
    }
}

impl AtmospherePreset {
    pub fn is_default(self) -> bool {
        self == Self::default()
    }

    fn from_toml_table(table: &toml::Table) -> Result<Self, String> {
        let d = Self::default();
        Ok(Self {
            fog_density: parse_clamped_f32(table.get("fog_density"), "atmosphere.fog_density", d.fog_density, FOG_DENSITY_RANGE)?,
            haze: parse_clamped_f32(table.get("haze"), "atmosphere.haze", d.haze, HAZE_SCALE_RANGE)?,
            sky_saturation: parse_clamped_f32(table.get("sky_saturation"), "atmosphere.sky_saturation", d.sky_saturation, SKY_SATURATION_RANGE)?,
            shafts: parse_clamped_f32(table.get("shafts"), "atmosphere.shafts", d.shafts, SHAFTS_SCALE_RANGE)?,
        })
    }

    fn append_toml(self, out: &mut String) {
        if self.is_default() {
            return;
        }
        let d = Self::default();
        out.push_str("\n[atmosphere]\n");
        if self.fog_density != d.fog_density {
            out.push_str(&format!("fog_density = {:?}\n", self.fog_density));
        }
        if self.haze != d.haze {
            out.push_str(&format!("haze = {:?}\n", self.haze));
        }
        if self.sky_saturation != d.sky_saturation {
            out.push_str(&format!("sky_saturation = {:?}\n", self.sky_saturation));
        }
        if self.shafts != d.shafts {
            out.push_str(&format!("shafts = {:?}\n", self.shafts));
        }
    }
}

/// Optional 3D LUT grading (`[lut]`) applied by `lut.rs` (`lut.wesl`) after tonemapping
/// and before `ImageSpaceGrade` [design]. `file: None` or `strength == 0.0` is an exact no-op.
#[derive(Clone, Debug, PartialEq)]
pub struct LutPreset {
    /// Relative `.cube` path inside `<NVForever home>\Tonemapping\`, `/`-separated (checked
    /// by `lut::validate_lut_rel_path`, the same on every platform).
    pub file: Option<String>,
    /// Blend strength in `0..=1` (`0` off, `1` full LUT; defaults to `1.0` when `file` is set).
    pub strength: f32,
}

impl Default for LutPreset {
    fn default() -> Self {
        Self { file: None, strength: 1.0 }
    }
}

impl LutPreset {
    fn from_toml_table(table: &toml::Table) -> Result<Self, String> {
        let file = match table.get("file") {
            None => None,
            Some(toml::Value::String(s)) if s.trim().is_empty() => None,
            Some(toml::Value::String(s)) => Some(crate::lut::validate_lut_rel_path(s)?),
            Some(_) => return Err("lut.file is not text".into()),
        };
        let strength = parse_clamped_f32(table.get("strength"), "lut.strength", 1.0, (0.0, 1.0))?;
        Ok(Self { file, strength })
    }

    fn append_toml(&self, out: &mut String) {
        let Some(file) = &self.file else { return };
        let v = toml::Value::String(file.clone());
        out.push_str(&format!("\n[lut]\nfile = {v}\n"));
        if self.strength != 1.0 {
            out.push_str(&format!("strength = {:?}\n", self.strength));
        }
    }
}

fn parse_clamped_f32(value: Option<&toml::Value>, label: &str, default: f32, (lo, hi): (f32, f32)) -> Result<f32, String> {
    match value {
        None => Ok(default),
        Some(toml::Value::Float(f)) if f.is_finite() => Ok((*f as f32).clamp(lo, hi)),
        Some(toml::Value::Integer(i)) => Ok((*i as f32).clamp(lo, hi)),
        Some(_) => Err(format!("{label} is not a number")),
    }
}

fn parse_optional_text(value: Option<&toml::Value>, label: &str, max_chars: usize) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(toml::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.chars().take(max_chars).collect()))
            }
        }
        Some(_) => Err(format!("{label} is not text")),
    }
}

/// Built-in Mojave Filmic bloom defaults.
const MOJAVE_FILMIC_BLOOM: BloomPreset = BloomPreset { intensity: 1.08, threshold: 0.0, halation: 0.15 };

/// Copyable per-frame subset of a [`TonePreset`] read by rendering systems without heap
/// allocation or `String` cloning.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneVisualValues {
    pub bloom: BloomPreset,
    pub post: PostPreset,
    pub lighting: LightingPreset,
    pub adaptation: AdaptationPreset,
    pub atmosphere: AtmospherePreset,
}

/// The tonemapping values: in `[tonemapping]`, or at the top level (0.9.0's place).
const TONEMAPPING_KEYS: &[&str] = &["curve", "exposure", "contrast", "highlights", "temperature", "tint", "post_saturation"];
/// The metadata keys, top level only.
const METADATA_KEYS: &[&str] = &["format", "name", "author", "description"];
const SECTION_KEYS: &[&str] = &["saturation", "gamma", "gain", "lift"];
/// The multipliers of every `[lighting…]` table.
const LIGHTING_KEYS: &[&str] = &["sun", "sky", "ambient", "ao"];
/// The tables a preset file may hold, by dotted path, and the keys each takes. A table this
/// build reads is one line here; a path that is the start of another (`grade`) is a plain
/// holder of tables.
const KNOWN_TABLES: &[(&str, &[&str])] = &[
    ("tonemapping", TONEMAPPING_KEYS),
    ("grade.shadows", SECTION_KEYS),
    ("grade.midtones", SECTION_KEYS),
    ("grade.highlights", SECTION_KEYS),
    ("bloom", &["intensity", "threshold", "halation"]),
    ("post", &["sharpening", "warmth", "vignette", "film_grain"]),
    ("lighting", LIGHTING_KEYS),
    ("lighting.exterior", LIGHTING_KEYS),
    ("lighting.exterior.day", LIGHTING_KEYS),
    ("lighting.exterior.sunset", LIGHTING_KEYS),
    ("lighting.exterior.night", LIGHTING_KEYS),
    ("lighting.interior", LIGHTING_KEYS),
    ("adaptation", &["ev_bias", "speed"]),
    ("atmosphere", &["fog_density", "haze", "sky_saturation", "shafts"]),
    ("lut", &["file", "strength"]),
];

/// The keys and tables of a preset file this build does not read, as dotted paths
/// (`grade.shadow`, `Bloom`, `bloom.intesity`), in the parsed table's order. An unknown
/// table is named once, not its contents, so a newer build's whole section costs one name.
pub fn unknown_keys(table: &toml::Table) -> Vec<String> {
    fn walk(table: &toml::Table, path: &str, out: &mut Vec<String>) {
        let own: &[&str] = KNOWN_TABLES.iter().find(|(p, _)| *p == path).map_or(&[] as &[&str], |(_, keys)| *keys);
        for (key, value) in table {
            let full = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
            let known_key = own.contains(&key.as_str()) || (path.is_empty() && (METADATA_KEYS.contains(&key.as_str()) || TONEMAPPING_KEYS.contains(&key.as_str())));
            if known_key {
                continue;
            }
            let holds_known = KNOWN_TABLES.iter().any(|(p, _)| *p == full || p.strip_prefix(full.as_str()).is_some_and(|rest| rest.starts_with('.')));
            match value {
                toml::Value::Table(t) if holds_known => walk(t, &full, out),
                // A known table's path holding a non-table is refused by the parser.
                _ if holds_known => {}
                _ => out.push(full),
            }
        }
    }
    let mut out = Vec::new();
    walk(table, "", &mut out);
    out
}

/// Log a preset file's unknown keys and tables, one line per file load (the file loads).
fn warn_unknown_keys(path: &Path, unknown: &[String]) {
    if !unknown.is_empty() {
        warn!(
            "tonemapping presets: {} has keys this build does not read, ignored (a typo, or made for a newer build): {}",
            path.display(),
            unknown.join(", ")
        );
    }
}

/// One shareable visual preset: metadata, tonemapping/grading, bloom/halation, and post
/// effects.
#[derive(Clone, Debug, PartialEq)]
pub struct TonePreset {
    pub name: String,
    /// Optional creator credit for shared presets.
    pub author: Option<String>,
    /// Optional short summary of the preset's look.
    pub description: Option<String>,
    /// Optional tonemapping curve (`default`, `tony_mc_mapface`, `agx`, `blender_filmic`).
    pub curve: PresetCurve,
    /// Exposure compensation in EV, before the curve.
    pub exposure: f32,
    /// Contrast of shadows, midtones and highlights alike (1: none).
    pub contrast: f32,
    /// Highlight roll-off, 0 (none) to 1.
    pub highlights: f32,
    /// CIE x white-balance temperature offset (-0.5..=0.5; positive = warmer).
    pub temperature: f32,
    /// CIE y white-balance tint offset (-0.5..=0.5; positive = magenta, negative = green).
    pub tint: f32,
    /// Saturation applied after tonemapping (0..=2; 1: neutral).
    pub post_saturation: f32,
    /// Per-section grading overrides for shadows, midtones, and highlights.
    pub shadows: SectionGrading,
    pub midtones: SectionGrading,
    pub highlights_grade: SectionGrading,
    /// Optional bloom and halation scaling (`[bloom]`).
    pub bloom: BloomPreset,
    /// Optional sharpening, warmth, vignette, and film grain (`[post]`).
    pub post: PostPreset,
    /// Optional time-of-day and interior/exterior lighting multipliers (`[lighting]`).
    pub lighting: LightingPreset,
    /// Optional eye-adaptation EV bias and speed multiplier (`[adaptation]`).
    pub adaptation: AdaptationPreset,
    /// Optional fog, haze, sky saturation, and light-shaft multipliers (`[atmosphere]`).
    pub atmosphere: AtmospherePreset,
    /// Optional `.cube` 3D LUT file and blend strength (`[lut]`).
    pub lut: LutPreset,
}

impl TonePreset {
    /// The built-in Default preset: no change to curve, grading, bloom, post, lighting,
    /// adaptation, atmosphere, or LUT.
    pub fn default_preset() -> Self {
        Self {
            name: DEFAULT_NAME.into(),
            author: None,
            description: None,
            curve: PresetCurve::Default,
            exposure: 0.0,
            contrast: 1.0,
            highlights: 0.0,
            temperature: 0.0,
            tint: 0.0,
            post_saturation: 1.0,
            shadows: SectionGrading::default(),
            midtones: SectionGrading::default(),
            highlights_grade: SectionGrading::default(),
            bloom: BloomPreset::default(),
            post: PostPreset::default(),
            lighting: LightingPreset::default(),
            adaptation: AdaptationPreset::default(),
            atmosphere: AtmospherePreset::default(),
            lut: LutPreset::default(),
        }
    }

    /// Built-in opt-in preset: Bevy's AgX curve with neutral grading, for AgX's highlight
    /// roll-off on the sun and bright light under Physical lighting [design]. Display-value
    /// sky layers use AgX's matching inverse curve (`lights.rs::active_tone_curve`,
    /// `tone_input.wesl`) so weather colours stay faithful [design, #7524].
    pub fn agx_neutral_preset() -> Self {
        Self {
            name: AGX_NEUTRAL_NAME.into(),
            description: Some("AgX curve with neutral grading: softer highlight roll-off.".into()),
            curve: PresetCurve::AgX,
            ..Self::default_preset()
        }
    }

    /// Built-in opt-in preset: AgX curve with subtle warm golden highlight roll-off, open
    /// desert shadow warmth, and gentle solar halation [design]. Keeps linear contrast at 1.0
    /// because Bevy's `ColorGradingSection::contrast` pivots around linear 0.5
    /// (`0.5 + (c - 0.5) * contrast`) [documented:
    /// engine/vendor/bevy_core_pipeline/src/tonemapping.wesl, `sectional_color_grading`],
    /// which crushes dark linear shadows above 1.0 [design].
    pub fn mojave_filmic_preset() -> Self {
        Self {
            name: MOJAVE_FILMIC_NAME.into(),
            description: Some("AgX curve with warm golden highlights, dusty desert shadow warmth, and gentle halation.".into()),
            curve: PresetCurve::AgX,
            exposure: 0.0,
            contrast: 1.0,
            highlights: 0.08,
            temperature: 0.018,
            tint: -0.006,
            post_saturation: 1.03,
            shadows: SectionGrading { saturation: 0.96, gamma: 1.02, gain: 1.0, lift: 0.002 },
            midtones: SectionGrading { saturation: 1.03, gamma: 1.0, gain: 1.0, lift: 0.0 },
            highlights_grade: SectionGrading { saturation: 0.95, gamma: 1.0, gain: 1.0, lift: 0.0 },
            bloom: MOJAVE_FILMIC_BLOOM,
            ..Self::default_preset()
        }
    }

    /// Built-in opt-in preset: crisp, cooler, lower-haze AgX desert daylight look with light
    /// sharpening and restrained bloom [design, #7524].
    pub fn mojave_clarity_preset() -> Self {
        Self {
            name: MOJAVE_CLARITY_NAME.into(),
            description: Some("Crisp, cooler AgX desert look with lighter haze, restrained bloom, and subtle sharpening.".into()),
            curve: PresetCurve::AgX,
            exposure: 0.0,
            contrast: 1.0,
            highlights: 0.04,
            temperature: -0.045,
            tint: 0.004,
            post_saturation: 1.04,
            shadows: SectionGrading { saturation: 0.98, gamma: 0.98, gain: 1.0, lift: 0.002 },
            midtones: SectionGrading { saturation: 1.04, gamma: 1.0, gain: 1.0, lift: 0.0 },
            highlights_grade: SectionGrading { saturation: 0.98, gamma: 1.0, gain: 1.0, lift: 0.0 },
            bloom: BloomPreset { intensity: 0.85, threshold: 0.05, halation: 0.0 },
            post: PostPreset { sharpening: 1.25, warmth: -0.10, vignette: 0.0, film_grain: 0.0 },
            atmosphere: AtmospherePreset { fog_density: 0.85, haze: 0.80, sky_saturation: 1.08, shafts: 1.0 },
            ..Self::default_preset()
        }
    }

    /// Built-in opt-in preset: moody desaturated Blender Filmic western look with subtle lens
    /// vignette, fine film grain, richer night/interior contrast, and dramatic light shafts
    /// [design, #7524]. Keeps linear contrast at 1.0 so dark linear shadows are not crushed.
    pub fn desert_noir_preset() -> Self {
        Self {
            name: DESERT_NOIR_NAME.into(),
            description: Some("Moody desaturated Blender Filmic look with subtle vignette, fine film grain, and richer nights.".into()),
            curve: PresetCurve::BlenderFilmic,
            exposure: -0.06,
            contrast: 1.0,
            highlights: 0.12,
            temperature: -0.015,
            tint: 0.008,
            post_saturation: 0.82,
            shadows: SectionGrading { saturation: 0.85, gamma: 1.06, gain: 0.96, lift: -0.004 },
            midtones: SectionGrading { saturation: 0.92, gamma: 1.02, gain: 1.0, lift: 0.0 },
            highlights_grade: SectionGrading { saturation: 0.90, gamma: 1.0, gain: 1.04, lift: 0.0 },
            bloom: BloomPreset { intensity: 1.15, threshold: 0.05, halation: 0.22 },
            post: PostPreset { sharpening: 1.0, warmth: -0.06, vignette: 0.18, film_grain: 0.08 },
            lighting: LightingPreset {
                day: LightingSlot { sun: 1.05, sky: 0.95, ambient: 0.95, ao: 1.15 },
                sunset: LightingSlot { sun: 1.12, sky: 0.95, ambient: 0.90, ao: 1.15 },
                night: LightingSlot { sun: 0.95, sky: 0.85, ambient: 0.82, ao: 1.15 },
                interior: LightingSlot { sun: 1.0, sky: 1.0, ambient: 0.90, ao: 1.15 },
            },
            atmosphere: AtmospherePreset { fog_density: 1.05, haze: 1.10, sky_saturation: 0.90, shafts: 1.25 },
            ..Self::default_preset()
        }
    }

    /// All built-in presets in settings-list order: `Default` first, then opt-in looks.
    pub fn builtins() -> [Self; 5] {
        [
            Self::default_preset(),
            Self::agx_neutral_preset(),
            Self::mojave_filmic_preset(),
            Self::mojave_clarity_preset(),
            Self::desert_noir_preset(),
        ]
    }

    /// The built-in presets, built once, for lookups that run every frame
    /// ([`TonePresets::effective_for_scene_ref`]) [design].
    fn builtins_static() -> &'static [Self; 5] {
        static BUILTINS: std::sync::LazyLock<[TonePreset; 5]> = std::sync::LazyLock::new(TonePreset::builtins);
        &BUILTINS
    }

    /// The built-in Default preset, built once.
    fn default_static() -> &'static Self {
        &Self::builtins_static()[0]
    }

    /// Whether `name` belongs to a built-in preset (case-insensitive).
    pub fn is_builtin_name(name: &str) -> bool {
        BUILTIN_NAMES.iter().any(|b| b.eq_ignore_ascii_case(name))
    }

    /// The grading the preset lays on the world camera. Default's is Bevy's default.
    pub fn grading(&self) -> ColorGrading {
        let mut g = ColorGrading::default();
        g.global.exposure = self.exposure;
        g.global.temperature = self.temperature;
        g.global.tint = self.tint;
        g.global.post_saturation = self.post_saturation;
        self.shadows.apply_to(&mut g.shadows, self.contrast, 1.0);
        self.midtones.apply_to(&mut g.midtones, self.contrast, 1.0);
        let highlight_rolloff = 1.0 - HIGHLIGHTS_GAIN_DROP * self.highlights;
        self.highlights_grade.apply_to(&mut g.highlights, self.contrast, highlight_rolloff);
        g
    }

    /// The tonemapper component for the world camera (`linear_tonemap`: Physical lighting or
    /// `NVF_TONEMAP=tony`).
    pub fn effective_tonemapping(&self, linear_tonemap: bool) -> Tonemapping {
        self.curve.effective_bevy(linear_tonemap)
    }

    /// A preset file's text: `format`, `name`, optional metadata, the tonemapping values
    /// (top level, as 0.9.0 wrote and reads them, or in `[tonemapping]`), `[grade.*]`,
    /// `[bloom]`, and `[post]`. A value out of its range is held to it, a missing one takes
    /// Default's; the file's stem is the fallback name. Unknown keys and tables are ignored
    /// ([`Self::from_toml_checked`] names them).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_toml(text: &str, file_stem: &str) -> Result<Self, String> {
        Self::from_toml_checked(text, file_stem).map(|(p, _)| p)
    }

    /// [`Self::from_toml`], with the keys and tables the file has that this build does not
    /// know (dotted paths, [`unknown_keys`]): typos, or a newer build's sections.
    pub fn from_toml_checked(text: &str, file_stem: &str) -> Result<(Self, Vec<String>), String> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
        let preset = Self::from_table(&table, file_stem)?;
        Ok((preset, unknown_keys(&table)))
    }

    fn from_table(table: &toml::Table, file_stem: &str) -> Result<Self, String> {
        match table.get("format") {
            Some(toml::Value::Integer(FORMAT)) => {}
            Some(toml::Value::Integer(n)) => return Err(format!("format {n}, this build reads format {FORMAT}")),
            Some(_) => return Err("format is not a whole number".into()),
            None => return Err("no format line".into()),
        }
        let name = match table.get("name") {
            Some(toml::Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(toml::Value::String(_)) | None => file_stem.trim().to_string(),
            Some(_) => return Err("name is not text".into()),
        };
        if name.is_empty() {
            return Err("name is empty".into());
        }
        if name.eq_ignore_ascii_case(DEFAULT_NAME) {
            return Err(format!("the name {DEFAULT_NAME} is the built-in preset's"));
        }
        if let Some(builtin) = BUILTIN_NAMES[1..].iter().copied().find(|b| b.eq_ignore_ascii_case(&name)) {
            // Opt-in built-ins added after 0.9.0, which took files of these names: a file
            // that was the saved pick now resolves to the built-in, so the line says so.
            return Err(format!("the name {name} is now a built-in preset's; the built-in {builtin} is used for that name, not this file"));
        }
        let author = parse_optional_text(table.get("author"), "author", AUTHOR_MAX_CHARS)?;
        let description = parse_optional_text(table.get("description"), "description", DESCRIPTION_MAX_CHARS)?;

        let tone_table = match table.get("tonemapping") {
            None => None,
            Some(toml::Value::Table(t)) => Some(t),
            Some(_) => return Err("tonemapping is not a table".into()),
        };
        let grade_table = match table.get("grade") {
            None => None,
            Some(toml::Value::Table(t)) => Some(t),
            Some(_) => return Err("grade is not a table".into()),
        };
        let tone_get = |key: &str| -> Option<&toml::Value> {
            tone_table.and_then(|t| t.get(key)).or_else(|| table.get(key))
        };
        let curve = match tone_get("curve") {
            None => PresetCurve::Default,
            Some(toml::Value::String(s)) => PresetCurve::parse(s)?,
            Some(_) => return Err("curve is not text".into()),
        };
        let d = Self::default_preset();
        let value = |key: &str, default: f32, range: (f32, f32)| -> Result<f32, String> {
            parse_clamped_f32(tone_get(key), key, default, range)
        };
        let section = |key: &str| -> Result<SectionGrading, String> {
            let Some(gt) = grade_table else { return Ok(SectionGrading::default()) };
            match gt.get(key) {
                None => Ok(SectionGrading::default()),
                Some(toml::Value::Table(t)) => SectionGrading::from_toml_table(t, &format!("grade.{key}")),
                Some(_) => Err(format!("grade.{key} is not a table")),
            }
        };
        let bloom = match table.get("bloom") {
            None => BloomPreset::default(),
            Some(toml::Value::Table(t)) => BloomPreset::from_toml_table(t)?,
            Some(_) => return Err("bloom is not a table".into()),
        };
        let post = match table.get("post") {
            None => PostPreset::default(),
            Some(toml::Value::Table(t)) => PostPreset::from_toml_table(t)?,
            Some(_) => return Err("post is not a table".into()),
        };
        let lighting = match table.get("lighting") {
            None => LightingPreset::default(),
            Some(toml::Value::Table(t)) => LightingPreset::from_toml_table(t)?,
            Some(_) => return Err("lighting is not a table".into()),
        };
        let adaptation = match table.get("adaptation") {
            None => AdaptationPreset::default(),
            Some(toml::Value::Table(t)) => AdaptationPreset::from_toml_table(t)?,
            Some(_) => return Err("adaptation is not a table".into()),
        };
        let atmosphere = match table.get("atmosphere") {
            None => AtmospherePreset::default(),
            Some(toml::Value::Table(t)) => AtmospherePreset::from_toml_table(t)?,
            Some(_) => return Err("atmosphere is not a table".into()),
        };
        let lut = match table.get("lut") {
            None => LutPreset::default(),
            Some(toml::Value::Table(t)) => LutPreset::from_toml_table(t)?,
            Some(_) => return Err("lut is not a table".into()),
        };
        Ok(Self {
            name,
            author,
            description,
            curve,
            exposure: value("exposure", d.exposure, EXPOSURE_RANGE)?,
            contrast: value("contrast", d.contrast, CONTRAST_RANGE)?,
            highlights: value("highlights", d.highlights, HIGHLIGHTS_RANGE)?,
            temperature: value("temperature", d.temperature, TEMPERATURE_RANGE)?,
            tint: value("tint", d.tint, TINT_RANGE)?,
            post_saturation: value("post_saturation", d.post_saturation, POST_SATURATION_RANGE)?,
            shadows: section("shadows")?,
            midtones: section("midtones")?,
            highlights_grade: section("highlights")?,
            bloom,
            post,
            lighting,
            adaptation,
            atmosphere,
            lut,
        })
    }

    /// The preset as a shareable TOML file's text (the format [`Self::from_toml`] reads).
    pub fn to_toml(&self) -> String {
        let name = toml::Value::String(self.name.clone());
        let d = Self::default_preset();
        let mut out = format!(
            "# NVForever visual preset (docs/design/tonemapping-presets.md)\nformat = {FORMAT}\nname = {name}\n"
        );
        if let Some(author) = &self.author {
            let v = toml::Value::String(author.clone());
            out.push_str(&format!("author = {v}\n"));
        }
        if let Some(description) = &self.description {
            let v = toml::Value::String(description.clone());
            out.push_str(&format!("description = {v}\n"));
        }
        // Exposure, contrast and highlights stay at the top level, where 0.9.0's reader takes
        // them (it reads nothing else and skips the tables), so a file shared from this build
        // still gives those three on 0.9.0 [design].
        out.push_str(&format!(
            "exposure = {:?}\ncontrast = {:?}\nhighlights = {:?}\n",
            self.exposure, self.contrast, self.highlights
        ));
        let mut tone = String::new();
        if self.curve != PresetCurve::Default {
            tone.push_str(&format!("curve = {:?}\n", self.curve.as_str()));
        }
        if self.temperature != d.temperature {
            tone.push_str(&format!("temperature = {:?}\n", self.temperature));
        }
        if self.tint != d.tint {
            tone.push_str(&format!("tint = {:?}\n", self.tint));
        }
        if self.post_saturation != d.post_saturation {
            tone.push_str(&format!("post_saturation = {:?}\n", self.post_saturation));
        }
        if !tone.is_empty() {
            out.push_str("\n[tonemapping]\n");
            out.push_str(&tone);
        }
        self.shadows.append_toml(&mut out, "grade.shadows");
        self.midtones.append_toml(&mut out, "grade.midtones");
        self.highlights_grade.append_toml(&mut out, "grade.highlights");
        self.bloom.append_toml(&mut out);
        self.post.append_toml(&mut out);
        self.lighting.append_toml(&mut out);
        self.adaptation.append_toml(&mut out);
        self.atmosphere.append_toml(&mut out);
        self.lut.append_toml(&mut out);
        out
    }

    /// Human-readable one-line summary for `info!` logs. Preserves the exact stage-1 format
    /// when only exposure/contrast/highlights are set.
    pub(crate) fn log_summary(&self, linear_tonemap: bool) -> String {
        let mut parts = Vec::new();
        if self.curve != PresetCurve::Default {
            if self.curve.held_by_display_mode(linear_tonemap) {
                parts.push(format!("curve {} (display clip kept)", self.curve.as_str()));
            } else {
                parts.push(format!("curve {}", self.curve.as_str()));
            }
        }
        parts.push(format!("exposure {:+.2} EV", self.exposure));
        parts.push(format!("contrast {:.2}", self.contrast));
        parts.push(format!("highlights {:.2}", self.highlights));
        if !self.bloom.is_default() {
            parts.push(format!("bloom x{:.2} halation {:.2}", self.bloom.intensity, self.bloom.halation));
        }
        if !self.post.is_default() {
            parts.push(format!(
                "post sharp x{:.2} warmth {:+.2} vig {:.2} grain {:.2}",
                self.post.sharpening, self.post.warmth, self.post.vignette, self.post.film_grain
            ));
        }
        if !self.lighting.is_default() {
            parts.push("lighting overrides".into());
        }
        if !self.adaptation.is_default() {
            parts.push(format!("adapt {:+.2} EV x{:.2}", self.adaptation.ev_bias, self.adaptation.speed));
        }
        if !self.atmosphere.is_default() {
            parts.push(format!(
                "atmo fog x{:.2} haze x{:.2} sky-sat x{:.2} shafts x{:.2}",
                self.atmosphere.fog_density, self.atmosphere.haze, self.atmosphere.sky_saturation, self.atmosphere.shafts
            ));
        }
        if let Some(file) = &self.lut.file {
            parts.push(format!("lut {file} {:.0}%", self.lut.strength * 100.0));
        }
        format!("{} ({})", self.name, parts.join(", "))
    }
}

/// Disk provenance for a loaded user preset file, used for live hot-reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetSource {
    pub path: PathBuf,
    /// The stamp of the text last read (loaded, or refused as unparseable).
    pub stamp: Option<(SystemTime, u64)>,
    /// A newer stamp whose read failed and was already reported (retried each poll).
    pub unread_stamp: Option<(SystemTime, u64)>,
}

pub(crate) fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    Some((modified, meta.len()))
}

/// The presets' folder in a home.
pub fn presets_dir(home: &Path) -> PathBuf {
    home.join("Tonemapping")
}

/// Result of scanning `<NVForever home>\Tonemapping\` for user preset files.
pub struct LoadedPresets {
    pub presets: Vec<TonePreset>,
    pub sources: HashMap<String, PresetSource>,
    pub bad: Vec<(PathBuf, String)>,
}

/// The presets in `dir` with their disk provenance for live reload, sorted by name without
/// regard to case, plus the unreadable ones with why.
pub fn read_dir_with_sources(dir: &Path) -> LoadedPresets {
    let mut found = Vec::new();
    let mut sources = HashMap::new();
    let mut bad = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return LoadedPresets { presets: found, sources, bad };
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml")))
        .collect();
    paths.sort();
    for path in paths {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let stamp = file_stamp(&path);
        let parsed = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| TonePreset::from_toml_checked(&t, &stem));
        match parsed {
            Ok((p, _)) if found.iter().any(|q: &TonePreset| q.name.eq_ignore_ascii_case(&p.name)) => {
                bad.push((path, format!("the name {} is taken by an earlier file", p.name)));
            }
            Ok((p, unknown)) => {
                warn_unknown_keys(&path, &unknown);
                sources.insert(p.name.to_ascii_lowercase(), PresetSource { path, stamp, unread_stamp: None });
                found.push(p);
            }
            Err(e) => bad.push((path, e)),
        }
    }
    found.sort_by_key(|p| p.name.to_ascii_lowercase());
    LoadedPresets { presets: found, sources, bad }
}

/// The presets in `dir`, by name (case kept, sorted without regard to case), the unreadable
/// ones with why. Two files of one name: the first in file-name order is kept.
#[cfg(test)]
pub fn read_dir(dir: &Path) -> (Vec<TonePreset>, Vec<(PathBuf, String)>) {
    let loaded = read_dir_with_sources(dir);
    (loaded.presets, loaded.bad)
}

/// Outcome of polling the active user preset file for live reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadOutcome {
    /// Active preset is built-in, bypassed, missing provenance, or unchanged on disk.
    Unchanged,
    /// Active file preset was re-read and applied live.
    Reloaded { name: String, path: PathBuf },
    /// Active file changed on disk but failed to load; previous preset stays active.
    Failed { path: PathBuf, error: String },
}

/// The presets this run knows, the active one, and session-only A/B bypass state.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct TonePresets {
    /// The file presets (built-in presets are not among them).
    pub presets: Vec<TonePreset>,
    /// The active preset's name.
    pub active: String,
    /// Session-only A/B comparison bypass: when true, [`Self::effective_preset`] returns
    /// `Default` while keeping [`Self::active`] intact for toggling back and INI saving.
    pub bypassed: bool,
    /// Disk paths and file stamps keyed by lowercased preset name for live reload.
    pub sources: HashMap<String, PresetSource>,
    /// The visual preset editor's unsaved edits of the active preset (`crate::preset_editor`):
    /// while set, every lookup sees it in the active preset's place, the file watcher waits
    /// and [`apply_preset`] does not log each change. Always of the active preset; picking
    /// a preset drops it [design].
    pub draft: Option<TonePreset>,
}

impl Default for TonePresets {
    fn default() -> Self {
        Self { presets: Vec::new(), active: DEFAULT_NAME.into(), bypassed: false, sources: HashMap::new(), draft: None }
    }
}

impl TonePresets {
    /// Built-in presets (`Default` first, then opt-in looks), followed by the files' presets.
    pub fn names(&self) -> Vec<String> {
        TonePreset::builtins()
            .into_iter()
            .map(|p| p.name)
            .chain(self.presets.iter().map(|p| p.name.clone()))
            .collect()
    }

    /// The preset of this name (any case), built-in presets among them, borrowed: no
    /// allocation (the built-ins are built once).
    pub fn find_ref(&self, name: &str) -> Option<&TonePreset> {
        TonePreset::builtins_static()
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .or_else(|| self.presets.iter().find(|p| p.name.eq_ignore_ascii_case(name)))
    }

    /// The preset of this name (any case), built-in presets among them. The per-frame and
    /// pick paths use [`Self::find_ref`]; this owned form stays for callers that keep a copy.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn find(&self, name: &str) -> Option<TonePreset> {
        self.find_ref(name).cloned()
    }

    /// [`Self::active_preset`], borrowed: the editor's draft while one exists, so every
    /// consumer sees the edits with no second path.
    pub fn active_preset_ref(&self) -> &TonePreset {
        match &self.draft {
            Some(d) => d,
            None => self.base_preset_ref(),
        }
    }

    /// The active preset as built in or read from its file, without the editor's draft.
    pub fn base_preset_ref(&self) -> &TonePreset {
        match self.find_ref(&self.active) {
            Some(p) => p,
            None => TonePreset::default_static(),
        }
    }

    /// The editor's draft differs from the preset it was taken from.
    pub fn is_dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| d != self.base_preset_ref())
    }

    /// The selected preset (Default when its name is gone). Ignores [`Self::bypassed`].
    pub fn active_preset(&self) -> TonePreset {
        self.active_preset_ref().clone()
    }

    /// [`Self::effective_preset`], borrowed.
    pub fn effective_preset_ref(&self) -> &TonePreset {
        if self.bypassed {
            TonePreset::default_static()
        } else {
            self.active_preset_ref()
        }
    }

    /// The preset applied to rendering this frame: `Default` while [`Self::bypassed`] is true,
    /// otherwise [`Self::active_preset`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn effective_preset(&self) -> TonePreset {
        self.effective_preset_ref().clone()
    }

    /// [`Self::effective_for_scene`], borrowed: the per-frame systems (`post.rs`,
    /// `imagespace.rs`) use this one, which allocates nothing.
    pub fn effective_for_scene_ref(&self, in_studio: bool) -> &TonePreset {
        if in_studio {
            TonePreset::default_static()
        } else {
            self.effective_preset_ref()
        }
    }

    /// The preset applied to the main world camera: `Default` while inside the character
    /// creator studio (`in_studio`) or bypassed, otherwise [`Self::active_preset`]. An owned
    /// copy; the per-frame systems use [`Self::effective_for_scene_ref`].
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn effective_for_scene(&self, in_studio: bool) -> TonePreset {
        self.effective_for_scene_ref(in_studio).clone()
    }

    /// Zero-allocation per-frame rendering multipliers for the main world view, copied from
    /// [`Self::effective_for_scene_ref`]: exact defaults when `in_studio`, bypassed, or on a
    /// preset that leaves them alone (`Default`, `AgX Neutral`).
    pub fn effective_values(&self, in_studio: bool) -> SceneVisualValues {
        let p = self.effective_for_scene_ref(in_studio);
        SceneVisualValues { bloom: p.bloom, post: p.post, lighting: p.lighting, adaptation: p.adaptation, atmosphere: p.atmosphere }
    }

    /// The active file preset's `[lut]` when it names a `.cube` at a strength above 0, ignoring
    /// A/B bypass and the creator studio (`lut.rs` keeps that LUT loaded while the pass is off).
    /// `None` on built-in presets.
    pub fn selected_lut(&self) -> Option<&LutPreset> {
        if TonePreset::is_builtin_name(&self.active) {
            return None;
        }
        let p = self.presets.iter().find(|p| p.name.eq_ignore_ascii_case(&self.active))?;
        Some(&p.lut).filter(|l| l.file.is_some() && l.strength > 0.0)
    }

    /// The `[lut]` applied to the main world view: [`Self::selected_lut`], or `None` inside the
    /// creator studio or while bypassed.
    pub fn effective_lut(&self, in_studio: bool) -> Option<&LutPreset> {
        if in_studio || self.bypassed {
            None
        } else {
            self.selected_lut()
        }
    }

    /// Resolve time-of-day / interior lighting multipliers for the active preset (returns exact
    /// defaults on `Default`, when bypassed, or inside the character creator studio).
    pub fn effective_lighting(&self, in_studio: bool, interior: bool, sun_elevation_deg: f32) -> LightingSlot {
        self.effective_values(in_studio).lighting.resolve(interior, sun_elevation_deg)
    }

    /// Whether a non-Default preset is active and can be toggled for A/B comparison.
    pub fn can_toggle_bypass(&self) -> bool {
        !self.active_preset_ref().name.eq_ignore_ascii_case(DEFAULT_NAME)
    }

    /// Make the preset of this name active and clear any A/B bypass and the editor's draft;
    /// false: no such preset.
    pub fn pick(&mut self, name: &str) -> bool {
        let Some(found) = self.find_ref(name).map(|p| p.name.clone()) else { return false };
        if self.is_dirty() {
            info!("tonemapping presets: unsaved edits of {} dropped", self.active);
        }
        self.draft = None;
        self.active = found;
        self.bypassed = false;
        true
    }

    /// Flip A/B bypass for the active preset. Returns `None` when `Default` is active (nothing
    /// to compare against); otherwise returns `Some((active_name, now_bypassed))`.
    pub fn toggle_bypass(&mut self) -> Option<(&str, bool)> {
        if !self.can_toggle_bypass() {
            return None;
        }
        self.bypassed = !self.bypassed;
        Some((&self.active, self.bypassed))
    }

    /// Check the active file preset's metadata and reload it live if it changed on disk.
    /// Keeps the previous working preset active if a save fails to parse or collides with
    /// another preset's name (reported once, until the next save). A save that cannot be
    /// read (the file held by an editor or a virus scanner) is tried again at every poll
    /// and reported once.
    pub fn reload_active_from_disk(&mut self) -> ReloadOutcome {
        self.reload_active_with(|path| std::fs::read_to_string(path))
    }

    /// [`Self::reload_active_from_disk`] with the file read by `read` (tests stand in a
    /// failing read).
    fn reload_active_with(&mut self, read: impl FnOnce(&Path) -> std::io::Result<String>) -> ReloadOutcome {
        // The editor's draft waits on nothing outside: the file is read again after it goes.
        if self.bypassed || self.draft.is_some() {
            return ReloadOutcome::Unchanged;
        }
        let key = self.active.to_ascii_lowercase();
        let Some(source) = self.sources.get(&key) else {
            return ReloadOutcome::Unchanged;
        };
        let path = source.path.clone();
        let new_stamp = file_stamp(&path);
        if new_stamp.is_none() || new_stamp == source.stamp {
            return ReloadOutcome::Unchanged;
        }
        let text = match read(&path) {
            Ok(text) => text,
            Err(e) => {
                // The stamp stays the old one, so the next poll reads the file again.
                let Some(s) = self.sources.get_mut(&key) else { return ReloadOutcome::Unchanged };
                if s.unread_stamp == new_stamp {
                    return ReloadOutcome::Unchanged;
                }
                s.unread_stamp = new_stamp;
                return ReloadOutcome::Failed { path, error: format!("could not read it ({e}); trying again") };
            }
        };
        if let Some(s) = self.sources.get_mut(&key) {
            s.stamp = new_stamp;
            s.unread_stamp = None;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let updated = match TonePreset::from_toml_checked(&text, &stem) {
            Ok((p, unknown)) => {
                warn_unknown_keys(&path, &unknown);
                p
            }
            Err(error) => return ReloadOutcome::Failed { path, error },
        };
        let new_key = updated.name.to_ascii_lowercase();
        let current_idx = self.presets.iter().position(|p| p.name.eq_ignore_ascii_case(&self.active));
        let collision = self
            .presets
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != current_idx && p.name.eq_ignore_ascii_case(&updated.name));
        if collision {
            return ReloadOutcome::Failed { path, error: format!("the name {} is already taken by another preset", updated.name) };
        }
        let Some(idx) = current_idx else {
            return ReloadOutcome::Unchanged;
        };
        let new_name = updated.name.clone();
        self.presets[idx] = updated;
        self.active = new_name.clone();
        if new_key != key {
            if let Some(src) = self.sources.remove(&key) {
                self.sources.insert(new_key, src);
            }
            self.presets.sort_by_key(|p| p.name.to_ascii_lowercase());
        }
        ReloadOutcome::Reloaded { name: new_name, path }
    }
}

pub struct TonePresetsPlugin;

impl Plugin for TonePresetsPlugin {
    fn build(&self, app: &mut App) {
        let mut state = TonePresets::default();
        if let Some(home) = fnv_install::EngineHome::default_root() {
            let dir = presets_dir(&home);
            seed_test_preset(&dir);
            let loaded = read_dir_with_sources(&dir);
            for (path, why) in &loaded.bad {
                warn!("tonemapping presets: {} left out: {why}", path.display());
            }
            if !loaded.presets.is_empty() {
                info!("tonemapping presets: {} in {}", loaded.presets.len(), dir.display());
            }
            state.presets = loaded.presets;
            state.sources = loaded.sources;
        }
        app.insert_resource(state)
            .add_systems(
                Update,
                (
                    toggle_visual_preset.run_if(resource_exists::<Bindings>),
                    watch_active_preset,
                )
                    .before(crate::imagespace::update_grade)
                    .before(crate::sky::update_sky),
            )
            .add_systems(PostUpdate, apply_preset);
        add_choice_list(
            app,
            Setting {
                key: "tonemap-preset",
                group: "Graphics",
                label: "Tonemapping preset",
                note: "Visual look preset: tonemapping, grading, bloom, post, lighting and atmosphere. Default is the shipped look. Presets live in the Tonemapping folder.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            ChoiceList {
                names: |w| w.get_resource::<TonePresets>().map_or_else(|| TonePreset::builtins().into_iter().map(|p| p.name).collect(), TonePresets::names),
                chosen: |w| w.get_resource::<TonePresets>().map_or_else(|| DEFAULT_NAME.to_string(), |s| s.active_preset().name),
                pick: |w, name| w.get_resource_mut::<TonePresets>().is_some_and(|mut s| s.pick(name)),
                save: |w| w.get_resource::<TonePresets>().map_or_else(|| DEFAULT_NAME.to_string(), |s| s.active_preset().name),
                load: |w, text| {
                    let Some(mut s) = w.get_resource_mut::<TonePresets>() else { return false };
                    if !s.pick(text.trim()) {
                        info!("tonemapping presets: {} is not in the folder; Default", text.trim());
                        s.active = DEFAULT_NAME.into();
                        s.bypassed = false;
                    }
                    true
                },
                ask_keep: false,
            },
        );
    }
}

/// The smoke tests' preset (test aid `NVF_PLAY_TEST_TONE_PRESET=1` writes `"Smoke Dusk"`,
/// `=2` writes `"Smoke Stage 2"` with `[lighting]`/`[adaptation]`/`[atmosphere]`, `=3` writes
/// `"Smoke Stage 3"` with a `[lut]` and its `smoke-warm.cube`, only under an explicit
/// `NVFOREVER_HOME`, as the ground pack's aid: never into a player's home).
pub const TEST_PRESET_NAME: &str = "Smoke Dusk";

/// The `.cube` the `=3` test aid writes beside its preset.
const TEST_LUT_FILE: &str = "smoke-warm.cube";

fn seed_test_preset(dir: &Path) {
    let mode = std::env::var("NVF_PLAY_TEST_TONE_PRESET").ok();
    let mode = mode.as_deref().map(str::trim);
    if !matches!(mode, Some("1" | "2" | "3")) {
        return;
    }
    if !explicit_home(std::env::var_os("NVFOREVER_HOME")) {
        warn!("NVF_PLAY_TEST_TONE_PRESET: needs an explicit, non-empty NVFOREVER_HOME; nothing written");
        return;
    }
    if mode == Some("3") {
        // The same file each run (overwritten, never a new name), so the home does not grow.
        let cube = "\
# Smoke Stage 3 warm 2x2x2 LUT
TITLE \"Smoke Warm\"
LUT_3D_SIZE 2
0.02 0.01 0.00
1.00 0.02 0.00
0.02 0.98 0.00
1.00 0.98 0.02
0.00 0.02 0.92
1.00 0.04 0.92
0.02 0.98 0.92
1.00 0.99 0.94
";
        let cube_path = dir.join(TEST_LUT_FILE);
        if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&cube_path, cube)) {
            warn!("NVF_PLAY_TEST_TONE_PRESET: {}: {e}", cube_path.display());
            return;
        }
    }
    let (preset, filename) = if mode == Some("3") {
        (
            TonePreset {
                name: "Smoke Stage 3".into(),
                curve: PresetCurve::AgX,
                exposure: 0.15,
                bloom: BloomPreset { intensity: 1.1, threshold: 0.0, halation: 0.15 },
                lut: LutPreset { file: Some(TEST_LUT_FILE.into()), strength: 0.75 },
                ..TonePreset::default_preset()
            },
            "smoke-stage3.toml",
        )
    } else if mode == Some("2") {
        (
            TonePreset {
                name: "Smoke Stage 2".into(),
                curve: PresetCurve::AgX,
                bloom: BloomPreset { intensity: 1.15, threshold: 0.0, halation: 0.2 },
                post: PostPreset { sharpening: 0.9, warmth: 0.08, vignette: 0.1, film_grain: 0.02 },
                lighting: LightingPreset {
                    day: LightingSlot { sun: 1.15, sky: 1.1, ambient: 0.95, ao: 1.1 },
                    sunset: LightingSlot { sun: 1.25, sky: 1.05, ambient: 0.9, ao: 1.0 },
                    night: LightingSlot { sun: 0.85, sky: 0.75, ambient: 0.7, ao: 1.15 },
                    interior: LightingSlot { sun: 0.9, sky: 1.0, ambient: 0.85, ao: 1.1 },
                },
                adaptation: AdaptationPreset { ev_bias: -0.15, speed: 1.25 },
                atmosphere: AtmospherePreset { fog_density: 1.1, haze: 1.25, sky_saturation: 1.1, shafts: 1.2 },
                ..TonePreset::default_preset()
            },
            "smoke-stage2.toml",
        )
    } else {
        (
            TonePreset { name: TEST_PRESET_NAME.into(), exposure: 0.5, contrast: 1.1, highlights: 0.3, ..TonePreset::default_preset() },
            "smoke-dusk.toml",
        )
    };
    let path = dir.join(filename);
    match std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, preset.to_toml())) {
        Ok(()) => info!("NVF_PLAY_TEST_TONE_PRESET: wrote {}", path.display()),
        Err(e) => warn!("NVF_PLAY_TEST_TONE_PRESET: {}: {e}", path.display()),
    }
}

/// Whether `NVFOREVER_HOME`'s value names a home of the run's own: set and not empty.
/// `fnv_install` takes an empty value for unset, the player's default home [design, #5135;
/// as nvf_assets `ground_pack_home`].
fn explicit_home(value: Option<std::ffi::OsString>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

/// Handle the optional rebindable **Toggle Visual Preset** binding (A/B comparison against
/// Default). Unbound by default; reads keyboard, mouse, and controller bindings through
/// [`ControlInput`] during active play (`PlayState::Playing`).
fn toggle_visual_preset(
    input: ControlInput,
    play_state: Option<Res<State<nvf_play::PlayState>>>,
    mut state: ResMut<TonePresets>,
    mut messages: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
) {
    if play_state.as_deref().is_some_and(|s| *s.get() != nvf_play::PlayState::Playing) {
        return;
    }
    if !input.just_pressed(Control::ToggleVisualPreset) {
        return;
    }
    // Check via immutable ref first so pressing the key on Default never triggers change detection.
    if !state.as_ref().can_toggle_bypass() {
        return;
    }
    let Some((name, bypassed)) = state.toggle_bypass() else { return };
    let text = if bypassed {
        info!("tonemapping presets: {name} bypassed (showing Default)");
        format!("Visual preset bypassed (Default; was {name})")
    } else {
        info!("tonemapping presets: {name} restored");
        format!("Visual preset: {name}")
    };
    if let Some(m) = messages.as_mut() {
        m.push(nvf_play::script_events::Note { text, seconds: Some(2.5), ..Default::default() });
    }
}

/// Poll the active user preset file every [`HOT_RELOAD_POLL_SECS`] seconds for live authoring
/// edits. Performs zero filesystem work when Default or a built-in preset is active, and
/// only marks [`TonePresets`] changed when a file actually reloads.
fn watch_active_preset(
    time: Res<Time<Real>>,
    mut elapsed: Local<f32>,
    mut state: ResMut<TonePresets>,
    mut messages: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
) {
    let cur = state.as_ref();
    if cur.bypassed || cur.draft.is_some() || cur.sources.is_empty() || TonePreset::is_builtin_name(&cur.active) {
        *elapsed = 0.0;
        return;
    }
    *elapsed += time.delta_secs();
    if *elapsed < HOT_RELOAD_POLL_SECS {
        return;
    }
    *elapsed = 0.0;
    // Bypass change detection while polling so unchanged or failed checks never trigger
    // `apply_preset` or `sync_post_effects_preset`; call `set_changed()` only on reload.
    match state.bypass_change_detection().reload_active_from_disk() {
        ReloadOutcome::Unchanged => {}
        ReloadOutcome::Reloaded { name, path } => {
            state.set_changed();
            info!("tonemapping presets: reloaded {name} from {}", path.display());
            if let Some(m) = messages.as_mut() {
                m.push(nvf_play::script_events::Note {
                    text: format!("Visual preset reloaded: {name}"),
                    seconds: Some(2.5),
                    ..Default::default()
                });
            }
        }
        ReloadOutcome::Failed { path, error } => {
            warn!("tonemapping presets: reload of {} failed (keeping previous): {error}", path.display());
        }
    }
}

/// Lay the effective preset's grading and (when linear-light tonemapping is active) curve on
/// the world camera when the preset, creator studio state, or camera changes; logged once a
/// change.
pub(crate) fn apply_preset(
    state: Res<TonePresets>,
    creator: Option<Res<nvf_play::creator::CreatorMenu>>,
    mut was_studio: Local<bool>,
    mut cams: Query<(Ref<FlyCam>, &mut ColorGrading, Option<&mut Tonemapping>)>,
) {
    let in_studio = creator.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let studio_changed = in_studio != *was_studio && state.can_toggle_bypass() && !state.bypassed;
    *was_studio = in_studio;
    let state_changed = state.is_changed() || studio_changed;
    let mut linear_tonemap = None;
    let mut shown = false;
    for (cam, mut grading, tonemapping) in &mut cams {
        if !state_changed && !cam.is_added() {
            continue;
        }
        let linear = *linear_tonemap.get_or_insert_with(crate::lights::linear_tonemap_active);
        let (want_grading, want_tm) = camera_look(&state, in_studio, linear);
        if *grading != want_grading {
            *grading = want_grading;
        }
        if let Some(mut tm) = tonemapping {
            if *tm != want_tm {
                *tm = want_tm;
            }
        }
        // Not each change of the editor's draft (a dragged slider changes it every frame);
        // the editor logs its own lines.
        if !shown && state.draft.is_none() {
            info!("tonemapping presets: {}", state.effective_for_scene_ref(in_studio).log_summary(linear));
        }
        shown = true;
    }
}

/// What [`apply_preset`] lays on the world camera: the effective preset's grading and its
/// tonemapper (`linear`: [`crate::lights::linear_tonemap_active`], passed in so both sides
/// can be tested without a GPU or global state).
fn camera_look(state: &TonePresets, in_studio: bool, linear: bool) -> (ColorGrading, Tonemapping) {
    let preset = state.effective_for_scene_ref(in_studio);
    (preset.grading(), preset.effective_tonemapping(linear))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5135: the test preset is written only under a non-empty `NVFOREVER_HOME`; an empty one
    /// is the player's home.
    #[test]
    fn the_test_preset_wants_a_non_empty_home() {
        assert!(!explicit_home(None) && !explicit_home(Some("".into())));
        assert!(explicit_home(Some("smoke-home".into())));
    }

    #[test]
    fn default_is_bevys_default_grading_curve_bloom_and_post() {
        let d = TonePreset::default_preset();
        assert_eq!(d.grading(), ColorGrading::default());
        assert_eq!(d.curve, PresetCurve::Default);
        assert_eq!(d.effective_tonemapping(true), Tonemapping::TonyMcMapface);
        assert_eq!(d.effective_tonemapping(false), Tonemapping::TonyMcMapface);
        assert!(d.bloom.is_default());
        assert!(d.post.is_default());
        assert_eq!(TonePresets::default().active, DEFAULT_NAME);
        assert!(!TonePresets::default().bypassed);
    }

    #[test]
    fn curve_override_is_guarded_in_display_value_mode() {
        assert_eq!(PresetCurve::AgX.effective_bevy(true), Tonemapping::AgX);
        assert_eq!(PresetCurve::BlenderFilmic.effective_bevy(true), Tonemapping::BlenderFilmic);
        assert_eq!(PresetCurve::TonyMcMapface.effective_bevy(true), Tonemapping::TonyMcMapface);
        assert!(!PresetCurve::AgX.held_by_display_mode(true));

        // Display-value mode (SDR GAME_CLIP or HDR GAME_HDR): keep TonyMcMapface slot so
        // display-encoded scenes are never double-curved and >1.0 HDR headroom stays intact.
        assert_eq!(PresetCurve::AgX.effective_bevy(false), Tonemapping::TonyMcMapface);
        assert_eq!(PresetCurve::BlenderFilmic.effective_bevy(false), Tonemapping::TonyMcMapface);
        assert_eq!(PresetCurve::TonyMcMapface.effective_bevy(false), Tonemapping::TonyMcMapface);
        assert!(PresetCurve::AgX.held_by_display_mode(false));
        assert!(!PresetCurve::Default.held_by_display_mode(false));
    }

    #[test]
    fn a_preset_sets_exposure_contrast_and_highlight_gain() {
        let p = TonePreset { name: "Dusk".into(), exposure: 0.5, contrast: 1.2, highlights: 0.4, ..TonePreset::default_preset() };
        let g = p.grading();
        assert_eq!(g.global.exposure, 0.5);
        assert_eq!((g.shadows.contrast, g.midtones.contrast, g.highlights.contrast), (1.2, 1.2, 1.2));
        assert!((g.highlights.gain - 0.8).abs() < 1e-6);
        assert_eq!((g.shadows.gain, g.midtones.gain), (1.0, 1.0));
        assert_eq!(p.log_summary(false), "Dusk (exposure +0.50 EV, contrast 1.20, highlights 0.40)");
    }

    #[test]
    fn extended_grading_bloom_and_post_round_trip_and_clamp() {
        // A file as 0.9.0 wrote it: three flat keys, nothing else.
        let released = TonePreset::from_toml(
            "# NVForever tonemapping preset (docs/design/tonemapping-presets.md)\nformat = 1\nname = \"Legacy Dusk\"\nexposure = 0.5\ncontrast = 1.1\nhighlights = 0.3\n",
            "legacy",
        )
        .unwrap();
        assert_eq!(
            released,
            TonePreset { name: "Legacy Dusk".into(), exposure: 0.5, contrast: 1.1, highlights: 0.3, ..TonePreset::default_preset() }
        );

        let rich = TonePreset {
            name: "Custom \"Desert\"".into(),
            author: Some("Courier".into()),
            description: Some("Warm sunset look with gentle halation.".into()),
            curve: PresetCurve::BlenderFilmic,
            exposure: -0.2,
            contrast: 1.08,
            highlights: 0.15,
            temperature: 0.06,
            tint: 0.01,
            post_saturation: 1.05,
            shadows: SectionGrading { saturation: 0.95, gamma: 0.97, gain: 1.02, lift: 0.005 },
            midtones: SectionGrading::default(),
            highlights_grade: SectionGrading { saturation: 0.9, gamma: 1.05, gain: 0.95, lift: 0.0 },
            bloom: BloomPreset { intensity: 1.35, threshold: -0.1, halation: 0.25 },
            post: PostPreset { sharpening: 0.8, warmth: 0.15, vignette: 0.12, film_grain: 0.04 },
            lighting: LightingPreset {
                day: LightingSlot { sun: 1.15, sky: 1.05, ambient: 0.95, ao: 1.1 },
                sunset: LightingSlot { sun: 1.25, sky: 1.1, ambient: 0.9, ao: 1.0 },
                night: LightingSlot { sun: 0.8, sky: 0.7, ambient: 0.65, ao: 1.2 },
                interior: LightingSlot { sun: 0.9, sky: 1.0, ambient: 0.8, ao: 1.15 },
            },
            adaptation: AdaptationPreset { ev_bias: -0.25, speed: 1.5 },
            atmosphere: AtmospherePreset { fog_density: 1.2, haze: 1.4, sky_saturation: 1.1, shafts: 1.3 },
            lut: LutPreset::default(),
        };
        assert_eq!(TonePreset::from_toml(&rich.to_toml(), "x").unwrap(), rich);
        // 0.9.0's reader takes exposure, contrast and highlights from the top level only: the
        // written file keeps them there and the newer keys in their tables.
        let written: toml::Table = rich.to_toml().parse().unwrap();
        let top = |key: &str| written.get(key).and_then(toml::Value::as_float).map(|f| f as f32);
        assert_eq!((top("exposure"), top("contrast"), top("highlights")), (Some(-0.2), Some(1.08), Some(0.15)));
        let tone = written.get("tonemapping").and_then(toml::Value::as_table).unwrap();
        assert!(tone.contains_key("curve") && tone.contains_key("temperature"));
        assert!(!tone.contains_key("exposure") && !tone.contains_key("contrast") && !tone.contains_key("highlights"));
        assert!(unknown_keys(&written).is_empty());
        // The [tonemapping] place is read too, and a file with nothing for it writes no table.
        let sectioned = TonePreset::from_toml("format = 1\n[tonemapping]\nexposure = 0.4\ncontrast = 0.9\nhighlights = 0.2\n", "S").unwrap();
        assert_eq!((sectioned.exposure, sectioned.contrast, sectioned.highlights), (0.4, 0.9, 0.2));
        assert!(!sectioned.to_toml().contains("[tonemapping]"));
        assert_eq!(TonePreset::from_toml(&sectioned.to_toml(), "S").unwrap(), sectioned);

        let wild = TonePreset::from_toml(
            "format = 1\n[tonemapping]\ncurve = \"AGX\"\nexposure = 9\ncontrast = 0\nhighlights = -1\ntemperature = 3\ntint = -3\npost_saturation = 9\n[grade.shadows]\nsaturation = -1\ngamma = 9\ngain = 0\nlift = 5\n[bloom]\nintensity = 9\nthreshold = -9\nhalation = 5\n[post]\nsharpening = 9\nwarmth = -5\nvignette = 5\nfilm_grain = -1\n",
            "Wild",
        )
        .unwrap();
        assert_eq!(
            (wild.name.as_str(), wild.curve, wild.exposure, wild.contrast, wild.highlights, wild.temperature, wild.tint, wild.post_saturation),
            ("Wild", PresetCurve::AgX, 3.0, 0.5, 0.0, 0.5, -0.5, 2.0)
        );
        assert_eq!((wild.shadows.saturation, wild.shadows.gamma, wild.shadows.gain, wild.shadows.lift), (0.0, 2.0, 0.25, 0.25));
        assert_eq!(wild.bloom, BloomPreset { intensity: 3.0, threshold: -0.5, halation: 0.7 });
        assert_eq!(wild.post, PostPreset { sharpening: 2.0, warmth: -1.0, vignette: 1.0, film_grain: 0.0 });
    }

    #[test]
    fn broken_or_foreign_files_are_refused_with_a_reason() {
        assert!(TonePreset::from_toml("exposure = 1\n", "a").unwrap_err().contains("format"));
        assert!(TonePreset::from_toml("format = 2\n", "a").unwrap_err().contains("format 2"));
        assert!(TonePreset::from_toml("format = 1\nexposure = \"bright\"\n", "a").unwrap_err().contains("exposure"));
        assert!(TonePreset::from_toml("format = 1\nname = \"default\"\n", "a").unwrap_err().contains("built-in"));
        assert!(TonePreset::from_toml("format = 1\nname = \"AgX Neutral\"\n", "a").unwrap_err().contains("built-in"));
        assert!(TonePreset::from_toml("format = 1\nname = \"mojave filmic\"\n", "a").unwrap_err().contains("built-in"));
        assert!(TonePreset::from_toml("format = 1\nname = \"Mojave Clarity\"\n", "a").unwrap_err().contains("built-in"));
        assert!(TonePreset::from_toml("format = 1\nname = \"desert noir\"\n", "a").unwrap_err().contains("built-in"));
        // A file named like a built-in added after 0.9.0: the line says the built-in is used.
        let why = TonePreset::from_toml("format = 1\n", "agx neutral").unwrap_err();
        assert!(why.contains("now a built-in") && why.contains("the built-in AgX Neutral is used"), "{why}");
        assert!(TonePreset::from_toml("format = 1\n", "   ").unwrap_err().contains("empty"));
        assert!(TonePreset::from_toml("format = 1\nauthor = 42\n", "a").unwrap_err().contains("author"));
        assert!(TonePreset::from_toml("format = 1\ndescription = 42\n", "a").unwrap_err().contains("description"));
        assert!(TonePreset::from_toml("format = 1\ncurve = \"aces\"\n", "a").unwrap_err().contains("curve"));
        assert!(TonePreset::from_toml("format = 1\ntonemapping = 1\n", "a").unwrap_err().contains("tonemapping"));
        assert!(TonePreset::from_toml("format = 1\nbloom = 1\n", "a").unwrap_err().contains("bloom"));
        assert!(TonePreset::from_toml("format = 1\npost = 1\n", "a").unwrap_err().contains("post"));
        assert!(TonePreset::from_toml("format = 1\n[bloom]\nintensity = \"high\"\n", "a").unwrap_err().contains("bloom.intensity"));
        assert!(TonePreset::from_toml("format = 1\n[post]\nvignette = \"soft\"\n", "a").unwrap_err().contains("post.vignette"));
        assert!(TonePreset::from_toml("format = [", "a").is_err());
    }

    #[test]
    fn the_folder_lists_good_files_by_name_and_names_the_bad_ones() {
        let dir = std::env::temp_dir().join(format!("nvf-tone-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.toml"), "format = 1\nname = \"bright\"\nexposure = 1\n").unwrap();
        std::fs::write(dir.join("a.toml"), "format = 1\nname = \"Amber\"\n").unwrap();
        std::fs::write(dir.join("c.toml"), "format = 1\nname = \"BRIGHT\"\n").unwrap();
        std::fs::write(dir.join("d.toml"), "not toml [").unwrap();
        std::fs::write(dir.join("e.txt"), "format = 1\n").unwrap();
        let (found, bad) = read_dir(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Amber", "bright"]);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad.iter().any(|(p, why)| p.ends_with("c.toml") && why.contains("taken")));
    }

    #[test]
    fn picking_and_bypass_toggle_behave_cleanly() {
        let mut s = TonePresets {
            presets: vec![TonePreset { name: "Dusk".into(), exposure: 1.0, ..TonePreset::default_preset() }],
            ..Default::default()
        };
        assert_eq!(s.names(), [DEFAULT_NAME, AGX_NEUTRAL_NAME, MOJAVE_FILMIC_NAME, MOJAVE_CLARITY_NAME, DESERT_NOIR_NAME, "Dusk"]);
        assert_eq!(s.toggle_bypass(), None, "Default has nothing to bypass");
        assert!(s.pick("mojave filmic"));
        assert_eq!(s.active, MOJAVE_FILMIC_NAME);
        assert_eq!(s.effective_preset().name, MOJAVE_FILMIC_NAME);

        // Toggle bypass on: effective becomes Default, active stays Mojave Filmic.
        assert_eq!(s.toggle_bypass(), Some((MOJAVE_FILMIC_NAME, true)));
        assert_eq!(s.active_preset().name, MOJAVE_FILMIC_NAME);
        assert_eq!(s.effective_preset(), TonePreset::default_preset());

        // Toggle bypass off: Mojave Filmic returns.
        assert_eq!(s.toggle_bypass(), Some((MOJAVE_FILMIC_NAME, false)));
        assert_eq!(s.effective_preset().name, MOJAVE_FILMIC_NAME);

        // Picking another preset clears bypass.
        assert_eq!(s.toggle_bypass(), Some((MOJAVE_FILMIC_NAME, true)));
        assert!(s.pick("dusk"));
        assert!(!s.bypassed);
        assert_eq!(s.effective_preset().name, "Dusk");

        assert!(!s.pick("Noon"));
        assert_eq!(s.active, "Dusk");
        s.active = "Gone".into();
        assert_eq!(s.active_preset(), TonePreset::default_preset());
    }

    #[test]
    fn sectional_color_grading_blends_shadows_into_midtones() {
        // Guards the vendored Bevy tonemapping.wesl fix: the shadow-to-midtone transition must
        // crossfade into `levels.x` (shadows), not `levels.z` (highlights), or any preset with
        // distinct shadow/highlight grading shows a hard contour band at level = midtone_range.x - 0.1.
        let src = include_str!("../../vendor/bevy_core_pipeline/src/tonemapping.wesl");
        let start = src.find("fn sectional_color_grading").expect("sectional_color_grading present");
        let body = &src[start..start + 1200];
        assert!(
            body.contains("levels.x = 1.0 - levels.y;"),
            "shadow-midtone blend must assign levels.x (shadows), not levels.z (highlights)"
        );
        assert!(!body.contains("levels.z = 1.0 - levels.y;"));
    }

    #[test]
    fn live_reload_updates_on_save_and_keeps_previous_on_syntax_error() {
        let dir = std::env::temp_dir().join(format!("nvf-tone-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("live.toml");
        std::fs::write(&file, "format = 1\nname = \"Live Look\"\n[tonemapping]\nexposure = 0.2\n").unwrap();
        let loaded = read_dir_with_sources(&dir);
        assert!(loaded.bad.is_empty());
        let mut state = TonePresets { presets: loaded.presets, sources: loaded.sources, ..Default::default() };
        assert!(state.pick("Live Look"));
        assert_eq!(state.reload_active_from_disk(), ReloadOutcome::Unchanged);

        // Edit with different length so file_stamp changes immediately even on coarse FS timestamps.
        std::fs::write(
            &file,
            "format = 1\nname = \"Live Look\"\n[tonemapping]\nexposure = 0.75\n[post]\nvignette = 0.2\n",
        )
        .unwrap();
        match state.reload_active_from_disk() {
            ReloadOutcome::Reloaded { name, .. } => assert_eq!(name, "Live Look"),
            other => panic!("expected Reloaded, got {other:?}"),
        }
        assert_eq!(state.effective_preset().exposure, 0.75);
        assert_eq!(state.effective_preset().post.vignette, 0.2);

        // Case-only rename keeps active casing in sync.
        std::fs::write(&file, "format = 1\nname = \"live look\"\n[tonemapping]\nexposure = 0.5\n").unwrap();
        match state.reload_active_from_disk() {
            ReloadOutcome::Reloaded { name, .. } => assert_eq!(name, "live look"),
            other => panic!("expected Reloaded, got {other:?}"),
        }
        assert_eq!(state.active, "live look");

        // Mid-edit broken syntax: returns Failed once and preserves the last working preset.
        std::fs::write(&file, "format = [broken").unwrap();
        assert!(matches!(state.reload_active_from_disk(), ReloadOutcome::Failed { .. }));
        assert_eq!(state.effective_preset().exposure, 0.5, "previous working preset preserved");
        assert_eq!(state.reload_active_from_disk(), ReloadOutcome::Unchanged, "same broken stamp does not spam");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save that cannot be read (the file held by an editor or a virus scanner) is not
    /// lost: the stamp stays, the next poll reads it again, and the failure is told once.
    #[test]
    fn live_reload_retries_a_save_it_could_not_read() {
        let dir = std::env::temp_dir().join(format!("nvf-tone-reload-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("held.toml");
        std::fs::write(&file, "format = 1\nname = \"Held\"\nexposure = 0.2\n").unwrap();
        let loaded = read_dir_with_sources(&dir);
        let mut state = TonePresets { presets: loaded.presets, sources: loaded.sources, ..Default::default() };
        assert!(state.pick("Held"));

        std::fs::write(&file, "format = 1\nname = \"Held\"\nexposure = 0.75\n# longer\n").unwrap();
        let held = |_: &Path| -> std::io::Result<String> { Err(std::io::Error::other("sharing violation")) };
        match state.reload_active_with(held) {
            ReloadOutcome::Failed { error, .. } => assert!(error.contains("trying again"), "{error}"),
            other => panic!("expected Failed, got {other:?}"),
        }
        assert_eq!(state.reload_active_with(held), ReloadOutcome::Unchanged, "told once, not every poll");
        assert_eq!(state.effective_preset().exposure, 0.2, "previous look stays while the file is held");

        // The file is free again, unchanged since: the save is applied now.
        assert!(matches!(state.reload_active_from_disk(), ReloadOutcome::Reloaded { .. }));
        assert_eq!(state.effective_preset().exposure, 0.75);
        assert_eq!(state.reload_active_from_disk(), ReloadOutcome::Unchanged);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_keys_and_tables_are_named_once_per_file() {
        let known = "format = 1\nname = \"A\"\nauthor = \"x\"\ndescription = \"y\"\nexposure = 0.1\ncurve = \"agx\"\n[tonemapping]\ntint = 0.1\n[grade.shadows]\nlift = 0.01\n[grade.midtones]\ngain = 1.1\n[grade.highlights]\ngamma = 1.1\n[bloom]\nhalation = 0.1\n[post]\nvignette = 0.1\n";
        assert_eq!(TonePreset::from_toml_checked(known, "a").unwrap().1, Vec::<String>::new());

        let typos = "format = 1\nexpsoure = 0.3\n[grade.shadow]\nlift = 0.01\n[Bloom]\nintensity = 2\n[bloom]\nintesity = 2\n[tonemapping]\nwarmth = 0.1\n";
        let (preset, mut unknown) = TonePreset::from_toml_checked(typos, "typos").unwrap();
        unknown.sort();
        assert_eq!(unknown, ["Bloom", "bloom.intesity", "expsoure", "grade.shadow", "tonemapping.warmth"]);
        assert_eq!(preset.bloom, BloomPreset::default(), "the file still loads; the typos do nothing");

        // A newer build's sections cost one name each, not their contents.
        let newer = "format = 1\n[lighting.exterior.day]\nsun = 1.2\n[lighting.interior]\nambient = 0.9\n[lut]\nfile = \"a.cube\"\n";
        assert_eq!(TonePreset::from_toml_checked(newer, "n").unwrap().1, Vec::<String>::new());
        let typo = "format = 1\n[lighting.exterior.dusk]\nsun = 1.2\n[atmosphere]\nfog = 2.0\n[adaptation]\nspeed = 2.0\n[lut]\nstrenght = 0.5\n";
        assert_eq!(TonePreset::from_toml_checked(typo, "t").unwrap().1, ["atmosphere.fog", "lighting.exterior.dusk", "lut.strenght"]);
    }

    /// The world camera's grading and tonemapper, both sides of linear-light tonemapping:
    /// the curve override swaps `Tonemapping` only under it.
    #[test]
    fn camera_look_swaps_the_curve_only_under_linear_tonemapping() {
        let mut s = TonePresets::default();
        assert_eq!(camera_look(&s, false, true), (ColorGrading::default(), Tonemapping::TonyMcMapface));
        assert_eq!(camera_look(&s, false, false), (ColorGrading::default(), Tonemapping::TonyMcMapface));

        assert!(s.pick(MOJAVE_FILMIC_NAME));
        let mojave = TonePreset::mojave_filmic_preset().grading();
        assert_eq!(camera_look(&s, false, true), (mojave.clone(), Tonemapping::AgX));
        assert_eq!(camera_look(&s, false, false), (mojave, Tonemapping::TonyMcMapface), "display-value mode keeps its slot");
        assert_eq!(camera_look(&s, true, true), (ColorGrading::default(), Tonemapping::TonyMcMapface), "creator studio");

        s.presets.push(TonePreset { name: "Film".into(), curve: PresetCurve::BlenderFilmic, ..TonePreset::default_preset() });
        assert!(s.pick("film"));
        assert_eq!(camera_look(&s, false, true).1, Tonemapping::BlenderFilmic);
        assert!(s.toggle_bypass().is_some());
        assert_eq!(camera_look(&s, false, true), (ColorGrading::default(), Tonemapping::TonyMcMapface), "bypassed");
    }

    /// The per-frame lookup borrows: the built-ins are built once, a file preset is not cloned.
    #[test]
    fn the_per_frame_lookup_borrows() {
        let mut s = TonePresets {
            presets: vec![TonePreset { name: "Dusk".into(), exposure: 1.0, ..TonePreset::default_preset() }],
            ..Default::default()
        };
        assert!(std::ptr::eq(s.effective_for_scene_ref(false), TonePresets::default().effective_for_scene_ref(true)));
        assert!(s.pick("dusk"));
        assert!(std::ptr::eq(s.effective_for_scene_ref(false), &s.presets[0]));
        assert_eq!(s.effective_for_scene(false), s.presets[0]);
        assert!(s.pick(AGX_NEUTRAL_NAME));
        assert_eq!(*s.effective_for_scene_ref(false), TonePreset::agx_neutral_preset());
        assert_eq!(s.find_ref("AGX NEUTRAL").map(|p| p.name.as_str()), Some(AGX_NEUTRAL_NAME));
        assert_eq!(s.find("dusk").as_ref(), Some(&s.presets[0]));
        assert_eq!(s.find("nothing"), None);
    }

    #[test]
    fn watch_active_preset_only_marks_changed_on_actual_reload() {
        let dir = std::env::temp_dir().join(format!("nvf-tone-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("smoke-dusk.toml");
        let seed = TonePreset { name: TEST_PRESET_NAME.into(), exposure: 0.5, contrast: 1.1, highlights: 0.3, ..TonePreset::default_preset() };
        std::fs::write(&file, seed.to_toml()).unwrap();
        let loaded = read_dir_with_sources(&dir);
        assert!(loaded.bad.is_empty(), "{:?}", loaded.bad);
        let mut state = TonePresets { presets: loaded.presets, sources: loaded.sources, ..Default::default() };
        assert!(state.pick(TEST_PRESET_NAME));

        #[derive(Resource, Default)]
        struct ChangeCount(u32);
        let mut app = App::new();
        app.insert_resource(Time::<Real>::default());
        app.insert_resource(state);
        app.insert_resource(ChangeCount::default());
        app.add_systems(
            Update,
            (
                watch_active_preset,
                |s: Res<TonePresets>, mut c: ResMut<ChangeCount>| {
                    if s.is_changed() {
                        c.0 += 1;
                    }
                },
            )
                .chain(),
        );
        // Frame 1: initial insert marks changed once.
        app.update();
        assert_eq!(app.world().resource::<ChangeCount>().0, 1);

        // Advance time past HOT_RELOAD_POLL_SECS with unchanged file: must NOT mark changed.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(1));
        app.update();
        assert_eq!(app.world().resource::<ChangeCount>().0, 1, "unchanged poll must not trigger change detection");

        // Write a broken file and advance time: must NOT mark changed.
        std::fs::write(&file, "format = [broken").unwrap();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(1));
        app.update();
        assert_eq!(app.world().resource::<ChangeCount>().0, 1, "failed poll must not trigger change detection");

        // Write a valid update and advance time: MUST mark changed once.
        std::fs::write(&file, "format = 1\nname = \"Smoke Dusk\"\n[tonemapping]\nexposure = 0.9\n").unwrap();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(1));
        app.update();
        assert_eq!(app.world().resource::<ChangeCount>().0, 2, "successful reload marks changed once");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effective_for_scene_bypasses_in_creator_studio() {
        let mut s = TonePresets::default();
        assert!(s.pick(MOJAVE_FILMIC_NAME));
        assert_eq!(s.effective_for_scene(false).name, MOJAVE_FILMIC_NAME);
        assert_eq!(s.effective_for_scene(true), TonePreset::default_preset());

        // Zero-allocation `effective_values` must stay bit-identical with `effective_for_scene`
        // across all built-ins, user presets, bypass, and creator studio.
        let custom = TonePreset::from_toml(
            "format = 1\nname = \"Custom Stage 2\"\n[bloom]\nintensity = 1.2\n[post]\nvignette = 0.15\n[lighting]\nsun = 1.1\n[adaptation]\nev_bias = -0.2\n[atmosphere]\nhaze = 1.4\n",
            "custom",
        )
        .unwrap();
        s.presets.push(custom);
        for name in [DEFAULT_NAME, AGX_NEUTRAL_NAME, MOJAVE_FILMIC_NAME, MOJAVE_CLARITY_NAME, DESERT_NOIR_NAME, "Custom Stage 2"] {
            assert!(s.pick(name));
            for in_studio in [false, true] {
                let full = s.effective_for_scene(in_studio);
                let fast = s.effective_values(in_studio);
                assert_eq!(fast.bloom, full.bloom, "{name} studio={in_studio}");
                assert_eq!(fast.post, full.post, "{name} studio={in_studio}");
                assert_eq!(fast.lighting, full.lighting, "{name} studio={in_studio}");
                assert_eq!(fast.adaptation, full.adaptation, "{name} studio={in_studio}");
                assert_eq!(fast.atmosphere, full.atmosphere, "{name} studio={in_studio}");
            }
        }
        assert!(s.toggle_bypass().is_some());
        assert_eq!(s.effective_values(false), SceneVisualValues::default());
    }

    #[test]
    fn time_of_day_weights_blend_smoothly_and_sum_to_one() {
        assert_eq!(day_sunset_night_weights(-20.0), (0.0, 0.0, 1.0));
        assert_eq!(day_sunset_night_weights(-6.0), (0.0, 0.0, 1.0));
        assert_eq!(day_sunset_night_weights(4.0), (0.0, 1.0, 0.0));
        assert_eq!(day_sunset_night_weights(18.0), (1.0, 0.0, 0.0));
        assert_eq!(day_sunset_night_weights(60.0), (1.0, 0.0, 0.0));
        assert_eq!(day_sunset_night_weights(f32::NAN), (1.0, 0.0, 0.0));
        for deg in (-15..=45).step_by(3) {
            let (d, s, n) = day_sunset_night_weights(deg as f32);
            assert!(d >= 0.0 && s >= 0.0 && n >= 0.0, "non-negative at {deg}°");
            assert!((d + s + n - 1.0).abs() < 1e-6, "sum 1 at {deg}°: {d}+{s}+{n}");
        }
    }

    #[test]
    fn lighting_inheritance_resolution_and_stage2_clamping() {
        // Default resolves bit-identically everywhere.
        assert_eq!(LightingPreset::default().resolve(false, 7.5), LightingSlot::default());
        assert_eq!(LightingPreset::default().resolve(true, -10.0), LightingSlot::default());

        // Inheritance: [lighting] -> [lighting.exterior] -> day/sunset/night, and [lighting] -> [lighting.interior].
        let p = TonePreset::from_toml(
            "format = 1\nname = \"ENB Desert\"\n\
             [lighting]\nsun = 1.2\nao = 1.1\n\
             [lighting.exterior]\nsky = 1.3\n\
             [lighting.exterior.night]\nambient = 0.5\nsun = 0.7\n\
             [lighting.interior]\nambient = 0.8\n\
             [adaptation]\nev_bias = 9.0\nspeed = 0.01\n\
             [atmosphere]\nfog_density = -1.0\nhaze = 9.0\nsky_saturation = 5.0\nshafts = 4.0\n",
            "enb",
        )
        .unwrap();
        assert_eq!(p.lighting.day, LightingSlot { sun: 1.2, sky: 1.3, ambient: 1.0, ao: 1.1 });
        assert_eq!(p.lighting.sunset, LightingSlot { sun: 1.2, sky: 1.3, ambient: 1.0, ao: 1.1 });
        assert_eq!(p.lighting.night, LightingSlot { sun: 0.7, sky: 1.3, ambient: 0.5, ao: 1.1 });
        assert_eq!(p.lighting.interior, LightingSlot { sun: 1.2, sky: 1.0, ambient: 0.8, ao: 1.1 });
        assert_eq!(p.adaptation, AdaptationPreset { ev_bias: 2.0, speed: 0.1 });
        assert_eq!(p.atmosphere, AtmospherePreset { fog_density: 0.0, haze: 3.0, sky_saturation: 2.0, shafts: 3.0 });

        // Resolution blends night -> sunset cleanly and selects interior directly indoors.
        let mid_dusk = p.lighting.resolve(false, -1.0);
        assert!((mid_dusk.ambient - 0.75).abs() < 1e-5, "{mid_dusk:?}");
        assert_eq!(p.lighting.resolve(true, 45.0), p.lighting.interior);

        // Reject malformed stage-2 sections.
        assert!(TonePreset::from_toml("format = 1\nlighting = 1\n", "a").unwrap_err().contains("lighting"));
        assert!(TonePreset::from_toml("format = 1\n[lighting]\nexterior = 1\n", "a").unwrap_err().contains("lighting.exterior"));
        assert!(TonePreset::from_toml("format = 1\n[lighting]\ninterior = 1\n", "a").unwrap_err().contains("lighting.interior"));
        assert!(TonePreset::from_toml("format = 1\nadaptation = 1\n", "a").unwrap_err().contains("adaptation"));
        assert!(TonePreset::from_toml("format = 1\natmosphere = 1\n", "a").unwrap_err().contains("atmosphere"));
    }

    #[test]
    fn apply_preset_updates_grading_and_restores_default_on_bypass() {
        let mut app = App::new();
        app.insert_resource(TonePresets::default());
        app.add_systems(Update, apply_preset);
        let cam = app
            .world_mut()
            .spawn((FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }, ColorGrading::default(), Tonemapping::TonyMcMapface))
            .id();
        app.update();
        assert_eq!(*app.world().get::<ColorGrading>(cam).unwrap(), ColorGrading::default());

        assert!(app.world_mut().resource_mut::<TonePresets>().pick(MOJAVE_FILMIC_NAME));
        app.update();
        assert_eq!(*app.world().get::<ColorGrading>(cam).unwrap(), TonePreset::mojave_filmic_preset().grading());

        assert!(app.world_mut().resource_mut::<TonePresets>().toggle_bypass().is_some());
        app.update();
        assert_eq!(*app.world().get::<ColorGrading>(cam).unwrap(), ColorGrading::default());
        assert_eq!(*app.world().get::<Tonemapping>(cam).unwrap(), Tonemapping::TonyMcMapface);
    }

    /// A state with the smoke preset as a file in `dir` and active.
    fn with_smoke_file(dir: &Path) -> (TonePresets, PathBuf) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let file = dir.join("smoke-dusk.toml");
        let seed = TonePreset { name: TEST_PRESET_NAME.into(), exposure: 0.5, contrast: 1.1, highlights: 0.3, ..TonePreset::default_preset() };
        std::fs::write(&file, seed.to_toml()).unwrap();
        let loaded = read_dir_with_sources(dir);
        let mut s = TonePresets { presets: loaded.presets, sources: loaded.sources, ..Default::default() };
        assert!(s.pick(TEST_PRESET_NAME));
        (s, file)
    }

    #[test]
    fn a_draft_is_what_every_lookup_sees() {
        let mut s = TonePresets::default();
        assert!(s.pick(MOJAVE_FILMIC_NAME));
        let mut d = s.active_preset();
        d.exposure = 1.25;
        d.post.vignette = 0.4;
        s.draft = Some(d.clone());
        assert!(s.is_dirty());
        assert_eq!(s.active_preset_ref(), &d);
        assert_eq!(s.effective_preset_ref(), &d);
        assert_eq!(s.effective_values(false).post.vignette, 0.4);
        assert_eq!(s.base_preset_ref(), &TonePreset::mojave_filmic_preset());
        // The creator's studio and the A/B bypass still show Default.
        assert_eq!(s.effective_for_scene_ref(true), TonePreset::default_static());
        assert!(s.toggle_bypass().is_some());
        assert_eq!(s.effective_preset_ref(), TonePreset::default_static());
        // A draft equal to its base is not dirty.
        s.draft = Some(TonePreset::mojave_filmic_preset());
        assert!(!s.is_dirty());
    }

    #[test]
    fn revert_restores_the_look_bit_for_bit() {
        let mut s = TonePresets::default();
        assert!(s.pick(MOJAVE_FILMIC_NAME));
        let before = (camera_look(&s, false, true), s.effective_values(false));
        let mut d = s.active_preset();
        (d.contrast, d.bloom.halation, d.shadows.lift) = (1.3, 0.5, -0.1);
        s.draft = Some(d);
        assert_ne!(camera_look(&s, false, true), before.0);
        s.draft = None;
        assert_eq!((camera_look(&s, false, true), s.effective_values(false)), before);
    }

    #[test]
    fn picking_drops_the_draft() {
        let mut s = TonePresets::default();
        assert!(s.pick(AGX_NEUTRAL_NAME));
        s.draft = Some(TonePreset { exposure: 0.7, ..s.active_preset() });
        assert!(!s.pick("No Such Look"), "a missing name keeps the draft");
        assert!(s.draft.is_some());
        assert!(s.pick(MOJAVE_FILMIC_NAME));
        assert!(s.draft.is_none());
        assert_eq!(s.active_preset_ref(), &TonePreset::mojave_filmic_preset());
    }

    #[test]
    fn the_watcher_waits_while_a_draft_exists() {
        let dir = std::env::temp_dir().join(format!("nvf-tone-draft-watch-{}", std::process::id()));
        let (mut s, file) = with_smoke_file(&dir);
        let draft = TonePreset { exposure: -1.0, ..s.active_preset() };
        s.draft = Some(draft.clone());
        std::fs::write(&file, "format = 1\nname = \"Smoke Dusk\"\n[tonemapping]\nexposure = 0.9\n").unwrap();
        assert_eq!(s.reload_active_from_disk(), ReloadOutcome::Unchanged);
        assert_eq!(s.draft.as_ref(), Some(&draft), "the draft is kept");
        s.draft = None;
        assert!(matches!(s.reload_active_from_disk(), ReloadOutcome::Reloaded { .. }), "read once the draft goes");
        assert_eq!(s.active_preset_ref().exposure, 0.9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_preset_lays_the_draft_on_the_camera() {
        let mut app = App::new();
        app.insert_resource(TonePresets::default());
        app.add_systems(Update, apply_preset);
        let cam = app
            .world_mut()
            .spawn((FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }, ColorGrading::default(), Tonemapping::TonyMcMapface))
            .id();
        app.update();
        let draft = TonePreset { exposure: 0.8, temperature: 0.1, ..TonePreset::default_preset() };
        app.world_mut().resource_mut::<TonePresets>().draft = Some(draft.clone());
        app.update();
        assert_eq!(*app.world().get::<ColorGrading>(cam).unwrap(), draft.grading());
        app.world_mut().resource_mut::<TonePresets>().draft = None;
        app.update();
        assert_eq!(*app.world().get::<ColorGrading>(cam).unwrap(), ColorGrading::default());
    }

    #[test]
    fn lut_section_round_trips_and_rejects_traversal() {
        let p = TonePreset::from_toml(
            "format = 1\nname = \"Film LUT\"\n[lut]\nfile = \"luts/mojave.cube\"\nstrength = 0.65\n",
            "film",
        )
        .unwrap();
        assert_eq!(p.lut.file.as_deref(), Some("luts/mojave.cube"));
        assert!((p.lut.strength - 0.65).abs() < 1e-6);
        let round = TonePreset::from_toml(&p.to_toml(), "film").unwrap();
        assert_eq!(round, p);
        assert!(p.log_summary(true).contains("lut luts/mojave.cube 65%"));

        // Default strength when omitted with a file is 1.0; out-of-range strength clamps.
        let full = TonePreset::from_toml("format = 1\nname = \"Full\"\n[lut]\nfile = \"a.cube\"\n", "f").unwrap();
        assert_eq!(full.lut.strength, 1.0);
        let clamped = TonePreset::from_toml("format = 1\nname = \"Hi\"\n[lut]\nfile = \"a.cube\"\nstrength = 9.0\n", "f").unwrap();
        assert_eq!(clamped.lut.strength, 1.0);

        // Path traversal, absolute paths, non-.cube, and malformed tables are rejected.
        assert!(TonePreset::from_toml("format = 1\nname = \"Bad\"\n[lut]\nfile = \"../escape.cube\"\n", "b").is_err());
        assert!(TonePreset::from_toml("format = 1\nname = \"Bad\"\n[lut]\nfile = \"C:\\\\a.cube\"\n", "b").is_err());
        assert!(TonePreset::from_toml("format = 1\nname = \"Bad\"\n[lut]\nfile = \"not.png\"\n", "b").is_err());
        assert!(TonePreset::from_toml("format = 1\nname = \"Bad\"\nlut = 1\n", "b").is_err());

        // The effective LUT is off in the studio and while bypassed; the selected one stays (so
        // lut.rs keeps it loaded), and a strength of 0 or a built-in preset selects none.
        let mut s = TonePresets::default();
        s.presets.push(p);
        s.presets.push(TonePreset::from_toml("format = 1\nname = \"Zero\"\n[lut]\nfile = \"a.cube\"\nstrength = 0\n", "z").unwrap());
        assert!(s.pick("Film LUT"));
        assert_eq!(s.effective_lut(false).and_then(|l| l.file.as_deref()), Some("luts/mojave.cube"));
        assert!(s.effective_lut(true).is_none());
        assert!(s.toggle_bypass().is_some());
        assert!(s.effective_lut(false).is_none());
        assert_eq!(s.selected_lut().and_then(|l| l.file.as_deref()), Some("luts/mojave.cube"));
        assert!(s.pick("Zero"));
        assert!(s.selected_lut().is_none() && s.effective_lut(false).is_none());
        assert!(s.pick(DEFAULT_NAME));
        assert!(s.selected_lut().is_none());
    }

    #[test]
    fn curated_builtins_are_opt_in_distinct_and_round_trip_when_duplicated() {
        let builtins = TonePreset::builtins();
        assert_eq!(builtins.len(), BUILTIN_NAMES.len());
        assert_eq!(builtins[0], TonePreset::default_preset());
        assert_eq!(TonePresets::default().active, DEFAULT_NAME);

        // Every built-in is recognized case-insensitively, keeps linear contrast at 1.0 so
        // linear shadows are not crushed, and round-trips losslessly when duplicated under a
        // user name.
        for (i, preset) in builtins.iter().enumerate() {
            assert_eq!(preset.name, BUILTIN_NAMES[i]);
            assert!(TonePreset::is_builtin_name(&preset.name));
            assert!(TonePreset::is_builtin_name(&preset.name.to_ascii_uppercase()));
            assert_eq!(preset.contrast, 1.0, "{} keeps linear contrast at 1.0", preset.name);

            let mut dup = preset.clone();
            dup.name = format!("{} Copy", preset.name);
            let toml = dup.to_toml();
            let (parsed, unknown) = TonePreset::from_toml_checked(&toml, "copy").unwrap();
            assert!(unknown.is_empty(), "{} had unknown keys {unknown:?}", preset.name);
            assert_eq!(parsed, dup, "{} round-trips through TOML", preset.name);
        }

        // Mojave Clarity and Desert Noir provide distinct curves and looks.
        let clarity = TonePreset::mojave_clarity_preset();
        let noir = TonePreset::desert_noir_preset();
        assert_eq!(clarity.curve, PresetCurve::AgX);
        assert_eq!(noir.curve, PresetCurve::BlenderFilmic);
        assert!(clarity.post.sharpening > 1.0 && clarity.atmosphere.haze < 1.0);
        assert!(noir.post_saturation < 1.0 && noir.post.vignette > 0.0 && noir.post.film_grain > 0.0);
        assert_ne!(clarity.grading(), noir.grading());
    }
}
