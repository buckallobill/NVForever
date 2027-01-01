//! Opt-in Native Bevy Mods page (`Page::Mods`) unifying [design: `docs/spec-notes/mcm.md` §7]:
//! - Legacy MCM ESP/ESM mods (`fnv_game::mcm_driver::McmDriver`)
//! - MCM Extender JSON configs (`Data/MCM/*.json` via `fnv_game::mcm_json`)
//! - Native NVForever Wasm/Luau Code Mods (`crate::codemod_hooks::ConfigSchemaView`)
//!
//! **Off by default** (`NativeMcmConfig::default().enabled == false`): unmodded vanilla and
//! default modded installs stay on the baseline `StartMenu` / `MCM.xml` path (`tiles::mods`).
//! Opt in via `[UI] NativeMCM=1` in `NVForever.ini` or `NVF_PLAY_NATIVE_MCM=1`; the single
//! resolved [`NativeMcmConfig`] gates both `GameConfig::native_mcm` (before `Game::new`) and
//! the Bevy UI systems here.

use super::*;
use crate::codemod_hooks::CodemodLaunchHooks as Launch;
use crate::settings::SettingsFile;
use crate::codemod_hooks::{ConfigKeyView as ConfigKey, ConfigValueView as ConfigValue, ConfigWidgetView as ConfigWidget};
use fnv_game::mcm_driver::{McmDriver, McmOptionType, McmSnapshot};
use fnv_game::mcm_json::{self, IniCache, McmJsonMod, McmJsonOption, McmJsonScale};
use fnv_install::ini_get;
use fnv_util::words::{tr, trf};
use std::path::{Path, PathBuf};

/// INI section/key, settings row key, and environment variable for opting into Native MCM [design].
pub const INI_SECTION: &str = "UI";
pub const INI_KEY: &str = "NativeMCM";
pub const SETTING_KEY: &str = "native-mcm";
pub const ENV_OVERRIDE: &str = "NVF_PLAY_NATIVE_MCM";

/// Persisted preference shown by the Settings page row (defaults to `false`; read from and
/// written to `[UI] NativeMCM`). Separate from [`NativeMcmConfig::enabled`] so toggling in
/// Settings takes effect at the next start without mid-session desync between
/// `GameConfig::native_mcm` and the UI systems [design].
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeMcmSetting(pub bool);

/// Maximum rows displayed at once in the mod rail and right-hand option pane [design].
pub const MAX_VISIBLE_ROWS: usize = 14;
/// Maximum mod entries displayed in the left rail (1 row reserved for the live search bar) [design].
pub const fn rail_visible_rows() -> usize {
    MAX_VISIBLE_ROWS.saturating_sub(1)
}
/// Maximum rows displayed at once inside the choice-list modal [design].
pub const MAX_LIST_ROWS: usize = 10;
/// Maximum sync frames to wait for a legacy MCM script to answer `_DefaultScale = 1` before
/// clearing the request so Accept is never blocked indefinitely [design].
pub const LEGACY_DEFAULT_WAIT_MAX_FRAMES: u8 = 15;
/// Maximum sync frames to wait for a legacy MCM color script to answer `_ShowScale = 1` before
/// allowing Accept without manual edits [design].
pub const LEGACY_COLOR_INIT_WAIT_MAX_FRAMES: u8 = 4;

/// Single authoritative runtime configuration for opt-in Native MCM, propagated into both
/// `GameConfig::native_mcm` (before `Game::new`) and the Bevy UI [design].
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeMcmConfig {
    /// Default `false`: NVForever runs external `MCM.xml` / scripts unless explicitly opted in.
    pub enabled: bool,
    /// Optional Fallout New Vegas `Data` directory for discovering `Data/MCM/*.json`
    /// and read-only fallback reads from `Data/Config`.
    pub data_dir: Option<PathBuf>,
    /// Optional override for NVForever's writable mod config directory (defaults to
    /// `<home>/mods/Config` when [`Self::allow_home_writes`] is true, never `<game>/Data/Config`) [design].
    pub config_dir: Option<PathBuf>,
    /// Whether this run may write mod configs into NVForever's resolved home directory.
    /// Matches `script.rs` write-root gating: `false` during benchmarks (#5421) and unattended
    /// runs without an explicit `NVFOREVER_HOME` (and `false` by default) [design].
    pub allow_home_writes: bool,
}

fn parse_bool_flag(raw: &str) -> Option<bool> {
    nvf_settings_layout::parse_switch(raw)
}

impl NativeMcmConfig {
    /// Resolve Native MCM opt-in once from environment override (`NVF_PLAY_NATIVE_MCM`)
    /// or `NVForever.ini` `[UI] NativeMCM`, defaulting to `false` [design].
    pub fn from_run(env: Option<&str>, ini: &SettingsFile) -> Self {
        let allow_home_writes = !crate::benchmark_run() && ini.0.is_some();
        Self::from_run_with_home_writes(env, ini, allow_home_writes)
    }

    /// Resolve Native MCM opt-in with explicit control over whether home writes are permitted
    /// (`!benchmark_run() && (!unattended || own_home)`, matching `script.rs`) [design].
    pub fn from_run_with_home_writes(
        env: Option<&str>,
        ini: &SettingsFile,
        allow_home_writes: bool,
    ) -> Self {
        let enabled = env
            .and_then(parse_bool_flag)
            .or_else(|| {
                let path = ini.0.as_ref()?;
                let text = std::fs::read_to_string(path).ok()?;
                let val = ini_get(&text, INI_SECTION, INI_KEY)?;
                parse_bool_flag(&val)
            })
            .unwrap_or(false);
        Self {
            enabled,
            data_dir: None,
            config_dir: None,
            allow_home_writes,
        }
    }

    /// Resolve Native MCM opt-in for the running application (`SettingsFile::for_run`).
    pub fn for_run(unattended: bool) -> Self {
        let env = std::env::var(ENV_OVERRIDE).ok();
        let own_home = std::env::var_os(fnv_install::HOME_ENV).is_some_and(|h| !h.is_empty());
        let allow_home_writes = !crate::benchmark_run() && (!unattended || own_home);
        Self::from_run_with_home_writes(
            env.as_deref(),
            &SettingsFile::for_run(unattended),
            allow_home_writes,
        )
    }

    pub fn resolved_data_dir(&self) -> Option<PathBuf> {
        self.data_dir.clone().or_else(fnv_game::mod_files::data_dir)
    }

    /// Pure helper resolving NVForever's writable mod config directory for a given `home`
    /// (`<home>/mods/Config` when allowed, matching `EngineHome::mods` and never the game's
    /// `Data/Config`) [design].
    pub fn config_dir_for_home(&self, home: Option<&Path>) -> Option<PathBuf> {
        if let Some(dir) = &self.config_dir {
            return Some(dir.clone());
        }
        if !self.allow_home_writes {
            return None;
        }
        home.map(|r| fnv_install::EngineHome::new(r).mods().join("Config"))
    }

    /// Writable mod config directory inside NVForever's own home (`<home>/mods/Config`),
    /// matching `mod_files` write root (`EngineHome::mods`) and never the game's `Data/Config`
    /// (`docs/design/install-layout.md`) [design]. Returns `None` during benchmarks (#5421)
    /// or unattended runs without an explicit `NVFOREVER_HOME`.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir_for_home(fnv_install::EngineHome::default_root().as_deref())
    }

    /// Read-only fallback directory under the game's `Data/Config` for initial mod defaults
    /// when no override exists in [`Self::config_dir`] yet (`docs/design/install-layout.md`) [design].
    pub fn fallback_config_dir(&self) -> Option<PathBuf> {
        self.resolved_data_dir().map(|d| d.join("Config"))
    }
}

/// Legacy `StartMenu` tile availability reported by `crate::tiles::write` so a single owner
/// reconciles `ModsEntry` cleanly without scheduling races [design].
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyModsAvailable(pub bool);

/// Which backend owns an entry in the unified Mods left rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModSource {
    LegacyMcm {
        mod_index: u32,
        mod_index2: i32,
        name: String,
    },
    McmJson {
        json_index: usize,
        name: String,
    },
    CodeMod {
        id: String,
        name: String,
    },
}

impl ModSource {
    pub fn display_name(&self) -> &str {
        match self {
            Self::LegacyMcm { name, .. } | Self::McmJson { name, .. } | Self::CodeMod { name, .. } => name,
        }
    }

    pub fn tag(&self) -> &'static str {
        match self {
            Self::LegacyMcm { .. } => "MCM",
            Self::McmJson { .. } => "JSON",
            Self::CodeMod { .. } => "WASM",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeMcmFocus {
    #[default]
    ModRail,
    Search,
    Options,
    ScaleModal,
    ColorModal,
    ListModal,
    KeybindModal,
    TextModal,
}

/// Curated high-contrast preset swatches for the visual RGB color picker modal [design].
pub const COLOR_PRESETS: [(&str, [u8; 3]); 12] = [
    ("Amber", [255, 182, 66]),
    ("Green", [26, 255, 128]),
    ("Blue", [46, 207, 255]),
    ("White", [240, 240, 240]),
    ("Red", [255, 64, 64]),
    ("Cyan", [0, 229, 255]),
    ("Gold", [255, 215, 0]),
    ("Orange", [255, 128, 32]),
    ("Violet", [180, 110, 255]),
    ("Mint", [110, 255, 200]),
    ("Pink", [255, 110, 190]),
    ("Black", [0, 0, 0]),
];

/// Modal RGB color picker draft for Legacy MCM (`_type == 9`) and MCM Extender JSON (`type: 9`) [design].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorDraft {
    /// Legacy MCM option slot ID (`1..=36`), or `0` for JSON Extender drafts.
    pub option_id: u8,
    pub title: String,
    pub rgb: [u8; 3],
    /// Initial color captured on open (or after legacy init) for bounded fallback if a legacy
    /// script ignores `_DefaultScale` [design].
    pub initial_rgb: [u8; 3],
    pub active_channel: usize,
    /// Per-channel optional defaults (`None` preserves that channel's current value) [design].
    pub default_rgb: Option<[Option<u8>; 3]>,
    pub json_target: Option<(usize, usize, usize)>,
    /// True while a legacy color modal is still eligible to reconcile a delayed script `_ShowScale` response.
    pub awaiting_init: bool,
    pub init_wait_frames: u8,
    /// True once the user manually edited the draft so delayed init never clobbers user edits.
    pub user_edited: bool,
    pub awaiting_default: bool,
    pub default_wait_frames: u8,
    /// Per-channel dirty mask so partial resets only persist edited/reset channels [design].
    pub dirty_channels: [bool; 3],
}

impl ColorDraft {
    pub fn has_default(&self) -> bool {
        self.default_rgb.is_some() || self.json_target.is_none()
    }

    /// Whether pressing Accept/Enter may commit this draft right now.
    /// After `LEGACY_COLOR_INIT_WAIT_MAX_FRAMES`, Accept is allowed even if `awaiting_init`
    /// remains true so a direct-edit mod is not blocked while a slower script can still
    /// reconcile an untouched draft [design].
    pub fn can_accept(&self) -> bool {
        !self.awaiting_default
            && (!self.awaiting_init
                || self.user_edited
                || self.init_wait_frames >= LEGACY_COLOR_INIT_WAIT_MAX_FRAMES)
    }

    pub fn step(&mut self, delta: i32) {
        let ch = self.active_channel.min(2);
        let next = (i32::from(self.rgb[ch]) + delta).clamp(0, 255) as u8;
        self.rgb[ch] = next;
        self.dirty_channels[ch] = true;
        self.user_edited = true;
        self.awaiting_init = false;
        self.init_wait_frames = 0;
        self.awaiting_default = false;
        self.default_wait_frames = 0;
    }

    pub fn step_channel(&mut self, ch: usize, delta: i32) {
        let ch = ch.min(2);
        self.active_channel = ch;
        self.step(delta);
    }

    pub fn set_channel_fraction(&mut self, ch: usize, frac: f32) {
        let ch = ch.min(2);
        if !frac.is_finite() {
            return;
        }
        self.active_channel = ch;
        self.rgb[ch] = (frac.clamp(0.0, 1.0) * 255.0).round() as u8;
        self.dirty_channels[ch] = true;
        self.user_edited = true;
        self.awaiting_init = false;
        self.init_wait_frames = 0;
        self.awaiting_default = false;
        self.default_wait_frames = 0;
    }

    pub fn set_preset(&mut self, preset_idx: usize) {
        if let Some((_, rgb)) = COLOR_PRESETS.get(preset_idx) {
            self.rgb = *rgb;
            self.dirty_channels = [true; 3];
            self.user_edited = true;
            self.awaiting_init = false;
            self.init_wait_frames = 0;
            self.awaiting_default = false;
            self.default_wait_frames = 0;
        }
    }

    pub fn reset_to_default(&mut self) -> bool {
        let Some(defs) = self.default_rgb else {
            return false;
        };
        let mut any = false;
        for (i, slot) in defs.into_iter().enumerate() {
            if let Some(val) = slot {
                self.rgb[i] = val;
                self.dirty_channels[i] = true;
                any = true;
            }
        }
        if any {
            self.user_edited = true;
            self.awaiting_init = false;
            self.init_wait_frames = 0;
        }
        any
    }

    pub fn hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.rgb[0], self.rgb[1], self.rgb[2])
    }
}

/// Target metadata when [`ScaleDraft`] edits a bounded numeric WASM Code Mod setting [design].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeModScaleTarget {
    pub id: String,
    pub key: String,
    pub is_int: bool,
}

/// Safe finite clamp that never panics even if bounds are malformed [design].
pub fn safe_clamp(value: f64, min: f64, max: f64) -> Option<f64> {
    if !min.is_finite() || !max.is_finite() || min > max {
        return None;
    }
    let v = if value.is_finite() { value } else { min };
    Some(v.clamp(min, max))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScaleDraft {
    /// Legacy MCM option slot ID (`1..=36`), or `0` for JSON / CodeMod drafts.
    pub option_id: u8,
    pub title: String,
    pub multi: bool,
    pub scales: u8,
    pub active_slider: usize,
    pub labels: [String; 3],
    pub values: [f64; 3],
    pub mins: [f64; 3],
    pub maxs: [f64; 3],
    pub increments: [f64; 3],
    pub decimals: [u8; 3],
    pub suffix: String,
    /// If editing a JSON mod option directly, stores `(json_index, submenu_index, option_index)`.
    pub json_target: Option<(usize, usize, usize)>,
    /// If editing a bounded numeric WASM Code Mod setting directly.
    pub codemod_target: Option<CodeModScaleTarget>,
    /// Default value to reset the active slider to when pressing `R` (JSON / Code Mod sliders).
    /// Always `None` for Legacy MCM sliders, which query the mod script via `_DefaultScale`.
    pub default_value: Option<f64>,
    /// Per-channel optional default values for multi-channel JSON sliders (`type == 8`);
    /// `None` preserves that channel's existing value [design].
    pub default_values: Option<[Option<f64>; 3]>,
    /// True after `McmDriver::default_scale` has been sent and before the MCM script replies.
    pub awaiting_default: bool,
    pub default_wait_frames: u8,
    /// Per-channel dirty mask so partial MultiScale resets/edits only persist modified channels [design].
    pub dirty_channels: [bool; 3],
}

impl ScaleDraft {
    /// Whether pressing `R` in the slider modal can reset to a default.
    pub fn has_default(&self) -> bool {
        self.default_value.is_some()
            || self.default_values.is_some()
            || (self.json_target.is_none() && self.codemod_target.is_none())
    }

    /// Clamp and snap `raw` to `[min, max]` and the active slider's step and decimals,
    /// sharing [`McmJsonScale::normalize_value`] with the JSON binding layer [design].
    fn snap_value(&self, idx: usize, raw: f64) -> Option<f64> {
        let idx = idx.min(2);
        let lo = self.mins[idx];
        let hi = self.maxs[idx];
        let inc = self.increments[idx];
        let dec = self.decimals[idx].min(4);
        if let Some(sc) = McmJsonScale::validated(lo, hi, inc, dec) {
            sc.normalize_value(raw)
        } else {
            safe_clamp(raw, lo, hi)
        }
    }

    /// Set channel `idx` directly from a normalized `[0.0, 1.0]` pointer position on its track.
    pub fn set_fraction(&mut self, idx: usize, frac: f32) {
        let idx = idx.min(usize::from(self.scales.saturating_sub(1)).min(2));
        if !frac.is_finite() {
            return;
        }
        let lo = self.mins[idx];
        let hi = self.maxs[idx];
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return;
        }
        self.active_slider = idx;
        let raw = lo + f64::from(frac.clamp(0.0, 1.0)) * (hi - lo);
        if let Some(snapped) = self.snap_value(idx, raw) {
            self.values[idx] = snapped;
            self.dirty_channels[idx] = true;
        }
    }

    /// Step channel `idx` safely.
    pub fn step_channel(&mut self, idx: usize, dir: f64) {
        self.active_slider = idx.min(usize::from(self.scales.saturating_sub(1)).min(2));
        self.step(dir);
    }

    /// Reset the active slider (or channels with declared defaults for `default_values`) to
    /// default, clamped and snapped while preserving undeclared channels. Returns `true` if a
    /// default was applied.
    pub fn reset_to_default(&mut self) -> bool {
        if let Some(defs) = self.default_values {
            let count = usize::from(self.scales.clamp(1, 3));
            let mut any = false;
            for (i, slot) in defs.into_iter().enumerate().take(count) {
                if let Some(raw) = slot {
                    if let Some(val) = self.snap_value(i, raw) {
                        self.values[i] = val;
                        self.dirty_channels[i] = true;
                        any = true;
                    }
                }
            }
            return any;
        }
        let Some(raw) = self.default_value else {
            return false;
        };
        let idx = self.active_slider.min(2);
        if let Some(val) = self.snap_value(idx, raw) {
            self.values[idx] = val;
            self.dirty_channels[idx] = true;
            true
        } else {
            false
        }
    }

    /// Step the active slider safely; returns without panicking if bounds or increment are invalid.
    pub fn step(&mut self, dir: f64) {
        if !dir.is_finite() {
            return;
        }
        let idx = self.active_slider.min(2);
        let inc = self.increments[idx];
        if !inc.is_finite() || inc <= 0.0 {
            return;
        }
        let Some(clamped) = safe_clamp(self.values[idx] + dir * inc, self.mins[idx], self.maxs[idx]) else {
            return;
        };
        let dec = self.decimals[idx].min(4);
        let factor = 10_f64.powi(i32::from(dec));
        let rounded = (clamped * factor).round() / factor;
        if let Some(final_val) = safe_clamp(rounded, self.mins[idx], self.maxs[idx]) {
            self.values[idx] = final_val;
            self.dirty_channels[idx] = true;
        }
    }

    /// Build a validated [`ScaleDraft`] from a JSON option's [`McmJsonScale`], returning `None`
    /// if bounds are non-finite, reversed (`min > max`), or increment is non-positive [design].
    pub fn try_from_json(
        title: &str,
        suffix: &str,
        scale: &McmJsonScale,
        current: f64,
        target: (usize, usize, usize),
    ) -> Option<Self> {
        Self::try_from_json_with_default(title, suffix, scale, current, target, None)
    }

    /// Like [`Self::try_from_json`], carrying an optional explicit default for `R: Default`.
    pub fn try_from_json_with_default(
        title: &str,
        suffix: &str,
        scale: &McmJsonScale,
        current: f64,
        target: (usize, usize, usize),
        default_value: Option<f64>,
    ) -> Option<Self> {
        if !scale.is_valid() {
            return None;
        }
        let val = safe_clamp(current, scale.min, scale.max)?;
        Some(Self {
            option_id: 0,
            title: title.to_owned(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: [title.to_owned(), String::new(), String::new()],
            values: [val, 0.0, 0.0],
            mins: [scale.min, 0.0, 0.0],
            maxs: [scale.max, 0.0, 0.0],
            increments: [scale.increment, 1.0, 1.0],
            decimals: [scale.decimals.min(4), 0, 0],
            suffix: suffix.to_owned(),
            json_target: Some(target),
            codemod_target: None,
            default_value: default_value.filter(|v| v.is_finite()),
            default_values: None,
            awaiting_default: false,
            default_wait_frames: 0,
            dirty_channels: [false; 3],
        })
    }

    /// Build a validated multi-channel [`ScaleDraft`] for a JSON `MultiScale` (`type == 8`) option [design].
    pub fn try_from_json_multi(
        opt: &McmJsonOption,
        current: [f64; 3],
        target: (usize, usize, usize),
    ) -> Option<Self> {
        let count = opt.channel_count().clamp(1, 3);
        let mut labels = [String::new(), String::new(), String::new()];
        let mut values = [0.0; 3];
        let mut mins = [0.0; 3];
        let mut maxs = [100.0; 3];
        let mut increments = [1.0; 3];
        let mut decimals = [0u8; 3];
        for i in 0..count {
            let sc = opt.scale_for_channel(i);
            if !sc.is_valid() {
                return None;
            }
            let val = safe_clamp(current[i], sc.min, sc.max)?;
            labels[i] = opt
                .strings
                .get(i)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| format!("{} {}", opt.title, i + 1));
            values[i] = val;
            mins[i] = sc.min;
            maxs[i] = sc.max;
            increments[i] = sc.increment;
            decimals[i] = sc.decimals.min(4);
        }
        let defaults = opt.explicit_channel_defaults();
        Some(Self {
            option_id: 0,
            title: opt.title.clone(),
            multi: count > 1,
            scales: count as u8,
            active_slider: 0,
            labels,
            values,
            mins,
            maxs,
            increments,
            decimals,
            suffix: opt.suffix.clone(),
            json_target: Some(target),
            codemod_target: None,
            default_value: defaults.and_then(|d| d[0]),
            default_values: defaults,
            awaiting_default: false,
            default_wait_frames: 0,
            dirty_channels: [false; 3],
        })
    }

    /// Build a validated [`ScaleDraft`] from a bounded numeric WASM Code Mod setting [design].
    pub fn try_from_codemod(
        id: &str,
        key: &str,
        title: &str,
        setting: &ConfigKey,
        current_raw: &str,
    ) -> Option<Self> {
        let (is_int, default_val, min, max, cur, default_step, default_dec) = match (&setting.default, &setting.min, &setting.max) {
            (ConfigValue::Int(d), Some(ConfigValue::Int(lo)), Some(ConfigValue::Int(hi))) => {
                let c = current_raw.trim().parse::<i64>().unwrap_or(*d) as f64;
                (true, *d as f64, *lo as f64, *hi as f64, c, 1.0, 0u8)
            }
            (ConfigValue::Float(d), Some(ConfigValue::Float(lo)), Some(ConfigValue::Float(hi))) => {
                let c = current_raw.trim().parse::<f64>().unwrap_or(*d);
                (false, *d, *lo, *hi, c, 0.1, 2u8)
            }
            _ => return None,
        };
        let (step, decimals, suffix) = match &setting.widget {
            Some(ConfigWidget::Slider { step, decimals, suffix }) => (
                *step,
                if is_int { 0 } else { (*decimals).min(4) },
                suffix.clone().unwrap_or_default(),
            ),
            _ => (default_step, default_dec, String::new()),
        };
        if !min.is_finite() || !max.is_finite() || min > max || !step.is_finite() || step <= 0.0 {
            return None;
        }
        let val = safe_clamp(cur, min, max)?;
        Some(Self {
            option_id: 0,
            title: title.to_owned(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: [title.to_owned(), String::new(), String::new()],
            values: [val, 0.0, 0.0],
            mins: [min, 0.0, 0.0],
            maxs: [max, 0.0, 0.0],
            increments: [step, 1.0, 1.0],
            decimals: [decimals, 0, 0],
            suffix,
            json_target: None,
            codemod_target: Some(CodeModScaleTarget {
                id: id.to_owned(),
                key: key.to_owned(),
                is_int,
            }),
            default_value: default_val.is_finite().then_some(default_val),
            default_values: None,
            awaiting_default: false,
            default_wait_frames: 0,
            dirty_channels: [false; 3],
        })
    }
}

/// Backward-compatible alias returning a validated [`ScaleDraft`] (returns `None` on invalid bounds).
pub fn scale_draft_from_json(
    title: &str,
    suffix: &str,
    scale: &McmJsonScale,
    current: f64,
    target: (usize, usize, usize),
) -> Option<ScaleDraft> {
    ScaleDraft::try_from_json(title, suffix, scale, current, target)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListDraft {
    pub title: String,
    pub items: Vec<(u8, String, bool)>,
    pub cursor: usize,
    pub scroll: usize,
    pub json_target: Option<(usize, usize, usize)>,
    pub codemod_target: Option<(String, String)>,
}

/// Modal text editor draft for WASM Code Mod string / unbounded numeric settings [design].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDraft {
    pub id: String,
    pub key: String,
    pub title: String,
    pub value: String,
}

/// Interactive button markers for the native Mods page.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeMcmButton {
    ModRow(usize),
    SubMenuTab(usize),
    OptionRow(usize),
    ListPick(usize),
    SearchBox,
    Defaults,
    Back,
    ScaleTrack(usize),
    ScaleStep(usize, i32),
    ColorTrack(usize),
    ColorStep(usize, i32),
    ColorPreset(usize),
    ModalAccept,
    ModalDefault,
    ModalCancel,
}

/// Keep `scroll` in range so `selected` is always visible inside a viewport of `visible_rows` [design].
pub fn adjust_scroll(scroll: &mut usize, selected: usize, total: usize, visible_rows: usize) {
    if visible_rows == 0 || total <= visible_rows {
        *scroll = 0;
        return;
    }
    let max_scroll = total - visible_rows;
    if selected < *scroll {
        *scroll = selected;
    } else if selected >= *scroll + visible_rows {
        *scroll = selected + 1 - visible_rows;
    }
    *scroll = (*scroll).min(max_scroll);
}

/// Editable submenus for a JSON mod (skips banner-only splash submenus when editable ones exist).
pub fn editable_json_submenus(jm: &McmJsonMod) -> Vec<(usize, &fnv_game::mcm_json::McmJsonSubmenu)> {
    let editable: Vec<_> = jm
        .submenus
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.enabled
                && s.options
                    .iter()
                    .any(|o| o.kind != McmOptionType::Header && o.kind != McmOptionType::Spacer)
        })
        .collect();
    if editable.is_empty() {
        jm.submenus.iter().enumerate().collect()
    } else {
        editable
    }
}

/// Resolve the active JSON submenu `(real_index, &McmJsonSubmenu)` for `selected_submenu`.
pub fn active_json_submenu(
    jm: &McmJsonMod,
    selected_submenu: usize,
) -> Option<(usize, &fnv_game::mcm_json::McmJsonSubmenu)> {
    let list = editable_json_submenus(jm);
    if list.is_empty() {
        return None;
    }
    Some(list[selected_submenu.min(list.len() - 1)])
}

/// Live UI state for Native MCM while `Page::Mods` is open.
#[derive(Resource, Default, Clone, Debug)]
pub struct NativeMcmState {
    pub mods: Vec<ModSource>,
    pub json_mods: Vec<McmJsonMod>,
    pub json_loaded: bool,
    pub selected_mod: usize,
    pub mod_scroll: usize,
    pub selected_submenu: usize,
    pub selected_option: usize,
    pub option_scroll: usize,
    pub focus: NativeMcmFocus,
    pub legacy_snapshot: McmSnapshot,
    pub active_json_values: Vec<(usize, f64)>,
    pub active_json_multi: Vec<(usize, [f64; 3])>,
    pub ini_cache: IniCache,
    pub scale_draft: Option<ScaleDraft>,
    pub color_draft: Option<ColorDraft>,
    pub list_draft: Option<ListDraft>,
    pub text_draft: Option<TextDraft>,
    pub awaiting_keybind_json: Option<(usize, usize, usize)>,
    /// Pending WASM Code Mod keybind capture: `(mod_id, key, store_numeric_scancode)`.
    pub awaiting_keybind_codemod: Option<(String, String, bool)>,
    /// Active slider channel being mouse-dragged in `ScaleModal` or `ColorModal` [design].
    pub dragging_slider: Option<usize>,
    /// Last option row hovered by the pointer so stationary pointers across overlay redraws
    /// never overwrite keyboard hover and leaving all rows clears `_optionID` to `0` [design].
    pub last_pointer_hover: Option<usize>,
    /// Optional diagnostic status message (e.g. when every write binding rejects an edit) [design].
    pub status_message: Option<String>,
    pub search: String,
    pub was_open: bool,
    /// Last observed `(runtime_id, session_epoch)` so runtime replacement / new-game /
    /// save-load transitions invalidate discovery and transient state [design].
    pub last_session: Option<(u64, u64)>,
    /// Last logged option summary under `NVF_PLAY_TEST_MOD_LOG=1` (change-only) [design].
    pub last_mod_log: String,
    /// Cached writable `<home>/mods/Config` directory for the active Mods visit so open JSON
    /// pages perform zero per-frame `home_location::current()` disk reads [design].
    pub cached_config_dir: Option<Option<std::path::PathBuf>>,
    /// Cached read-only `<game>/Data/Config` fallback directory for the active Mods visit [design].
    pub cached_fallback_config_dir: Option<Option<std::path::PathBuf>>,
}

/// Filter installed code mods down to those that are currently enabled, grant `"config"`,
/// and declare at least one config key [design].
fn configurable_codemods(launch: &Launch) -> Vec<(String, String)> {
    launch.0.configurable_codemods()
}

impl NativeMcmState {
    /// Reset all discovery, selection, scroll, cached INI, search filter, and transient modal
    /// state on runtime replacement or new-game / save-load transitions (reopening the page
    /// within the same session keeps `search` intact via [`Self::clear_transient_page_state`]) [design].
    pub fn reset_for_session_change(&mut self) {
        self.mods.clear();
        self.json_mods.clear();
        self.json_loaded = false;
        self.selected_mod = 0;
        self.mod_scroll = 0;
        self.selected_submenu = 0;
        self.selected_option = 0;
        self.option_scroll = 0;
        self.focus = NativeMcmFocus::ModRail;
        self.legacy_snapshot = McmSnapshot::default();
        self.active_json_values.clear();
        self.active_json_multi.clear();
        self.ini_cache.clear();
        self.scale_draft = None;
        self.color_draft = None;
        self.list_draft = None;
        self.text_draft = None;
        self.awaiting_keybind_json = None;
        self.awaiting_keybind_codemod = None;
        self.dragging_slider = None;
        self.last_pointer_hover = None;
        self.status_message = None;
        self.search.clear();
        self.was_open = false;
        self.last_session = None;
        self.last_mod_log.clear();
        self.cached_config_dir = None;
        self.cached_fallback_config_dir = None;
    }

    /// Clear transient modal / keybind / INI cache state when leaving `Page::Mods` [design].
    pub fn clear_transient_page_state(&mut self) {
        self.scale_draft = None;
        self.color_draft = None;
        self.list_draft = None;
        self.text_draft = None;
        self.awaiting_keybind_json = None;
        self.awaiting_keybind_codemod = None;
        self.dragging_slider = None;
        self.last_pointer_hover = None;
        self.status_message = None;
        self.active_json_values.clear();
        self.active_json_multi.clear();
        self.ini_cache.clear();
        self.focus = NativeMcmFocus::ModRail;
        self.last_mod_log.clear();
        self.cached_config_dir = None;
        self.cached_fallback_config_dir = None;
    }

    /// Resolve and cache `<home>/mods/Config` once per Mods visit (zero per-frame disk reads) [design].
    pub(super) fn config_dir(&mut self, cfg: &NativeMcmConfig) -> Option<std::path::PathBuf> {
        self.cached_config_dir.get_or_insert_with(|| cfg.config_dir()).clone()
    }

    /// Resolve and cache `<game>/Data/Config` once per Mods visit [design].
    pub(super) fn fallback_config_dir(&mut self, cfg: &NativeMcmConfig) -> Option<std::path::PathBuf> {
        self.cached_fallback_config_dir
            .get_or_insert_with(|| cfg.fallback_config_dir())
            .clone()
    }

    /// Return indices into `self.mods` matching the current `search` filter.
    pub fn filtered_mod_indices(&self) -> Vec<usize> {
        let q = self.search.trim().to_ascii_lowercase();
        self.mods
            .iter()
            .enumerate()
            .filter(|(_, m)| q.is_empty() || m.display_name().to_ascii_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn modal_open(&self) -> bool {
        matches!(
            self.focus,
            NativeMcmFocus::ScaleModal
                | NativeMcmFocus::ColorModal
                | NativeMcmFocus::ListModal
                | NativeMcmFocus::KeybindModal
                | NativeMcmFocus::TextModal
        )
    }

    /// Number of columns for the currently selected mod / submenu (`1` or `2`).
    pub fn active_columns(&self) -> usize {
        match self.mods.get(self.selected_mod) {
            Some(ModSource::LegacyMcm { .. }) => usize::from(self.legacy_snapshot.columns.clamp(1, 2)),
            Some(ModSource::McmJson { json_index, .. }) => self
                .json_mods
                .get(*json_index)
                .and_then(|jm| active_json_submenu(jm, self.selected_submenu))
                .map_or(1, |(_, sm)| usize::from(sm.columns.clamp(1, 2))),
            _ => 1,
        }
    }

    /// Visible option row count for the currently active mod (1 row fewer when submenu tabs show).
    pub fn visible_option_rows(&self) -> usize {
        let has_tabs = match self.mods.get(self.selected_mod) {
            Some(ModSource::LegacyMcm { .. }) => self.legacy_snapshot.sub_menus.iter().any(|sm| sm.enabled),
            Some(ModSource::McmJson { json_index, .. }) => self
                .json_mods
                .get(*json_index)
                .is_some_and(|jm| editable_json_submenus(jm).len() > 1),
            _ => false,
        };
        if has_tabs {
            MAX_VISIBLE_ROWS.saturating_sub(1)
        } else {
            MAX_VISIBLE_ROWS
        }
    }

    /// Total option count for the currently selected mod / submenu.
    pub fn active_option_count(&self, launch: Option<&Launch>) -> usize {
        match self.mods.get(self.selected_mod) {
            Some(ModSource::LegacyMcm { .. }) => self.legacy_snapshot.options.len(),
            Some(ModSource::McmJson { json_index, .. }) => self
                .json_mods
                .get(*json_index)
                .and_then(|jm| active_json_submenu(jm, self.selected_submenu))
                .map_or(0, |(_, sm)| sm.options.len()),
            Some(ModSource::CodeMod { id, .. }) => launch
                .and_then(|l| l.0.schema_view(id))
                .map_or(0, |s| s.keys.len()),
            None => 0,
        }
    }

    /// Clamp `selected_option` and adjust `option_scroll` in whole rows so the selected option
    /// is always inside the visible viewport in both 1-column and 2-column layouts [design].
    pub fn clamp_option_cursor(&mut self, launch: Option<&Launch>) {
        let total = self.active_option_count(launch);
        if total == 0 {
            self.selected_option = 0;
            self.option_scroll = 0;
            return;
        }
        self.selected_option = self.selected_option.min(total - 1);
        let cols = self.active_columns();
        let vis_rows = self.visible_option_rows();
        if cols > 1 {
            let (sel_row, total_rows) = match self.mods.get(self.selected_mod) {
                Some(ModSource::LegacyMcm { .. }) => {
                    let sel_r = self
                        .legacy_snapshot
                        .options
                        .get(self.selected_option)
                        .map_or(0, |o| usize::from(o.id.saturating_sub(1)) / cols);
                    let max_r = self
                        .legacy_snapshot
                        .options
                        .iter()
                        .map(|o| usize::from(o.id.saturating_sub(1)) / cols + 1)
                        .max()
                        .unwrap_or(0);
                    (sel_r, max_r)
                }
                _ => (self.selected_option / cols, total.div_ceil(cols)),
            };
            let mut scroll_row = self.option_scroll / cols;
            adjust_scroll(&mut scroll_row, sel_row, total_rows, vis_rows);
            self.option_scroll = scroll_row * cols;
        } else {
            adjust_scroll(&mut self.option_scroll, self.selected_option, total, vis_rows);
        }
    }

    /// Rebuild the unified mod rail from Legacy MCM, MCM Extender JSON, and Code Mods.
    pub fn rebuild_mod_list(&mut self, launch: Option<&Launch>) {
        let prev = self.mods.get(self.selected_mod).cloned();
        let mut list = Vec::new();
        for m in &self.legacy_snapshot.mods {
            list.push(ModSource::LegacyMcm {
                mod_index: m.mod_index,
                mod_index2: m.mod_index2,
                name: m.name.clone(),
            });
        }
        for (idx, jm) in self.json_mods.iter().enumerate() {
            list.push(ModSource::McmJson {
                json_index: idx,
                name: jm.display_name.clone(),
            });
        }
        if let Some(launch) = launch {
            for (id, name) in configurable_codemods(launch) {
                list.push(ModSource::CodeMod { id, name });
            }
        }
        list.sort_by_key(|a| a.display_name().to_ascii_lowercase());
        self.selected_mod = prev
            .as_ref()
            .and_then(|p| list.iter().position(|m| m == p))
            .unwrap_or(0)
            .min(list.len().saturating_sub(1));
        self.mods = list;
        let visible_mods = self.filtered_mod_indices();
        let sel_pos = visible_mods
            .iter()
            .position(|&i| i == self.selected_mod)
            .unwrap_or(0);
        adjust_scroll(&mut self.mod_scroll, sel_pos, visible_mods.len(), rail_visible_rows());
    }
}

/// Map a Bevy `KeyCode` to its Fallout: New Vegas DirectInput (DX) scancode for MCM keybinds.
pub fn keycode_to_dx_scancode(code: KeyCode) -> Option<u32> {
    Some(match code {
        KeyCode::Digit1 => 0x02,
        KeyCode::Digit2 => 0x03,
        KeyCode::Digit3 => 0x04,
        KeyCode::Digit4 => 0x05,
        KeyCode::Digit5 => 0x06,
        KeyCode::Digit6 => 0x07,
        KeyCode::Digit7 => 0x08,
        KeyCode::Digit8 => 0x09,
        KeyCode::Digit9 => 0x0A,
        KeyCode::Digit0 => 0x0B,
        KeyCode::Minus => 0x0C,
        KeyCode::Equal => 0x0D,
        KeyCode::Tab => 0x0F,
        KeyCode::KeyQ => 0x10,
        KeyCode::KeyW => 0x11,
        KeyCode::KeyE => 0x12,
        KeyCode::KeyR => 0x13,
        KeyCode::KeyT => 0x14,
        KeyCode::KeyY => 0x15,
        KeyCode::KeyU => 0x16,
        KeyCode::KeyI => 0x17,
        KeyCode::KeyO => 0x18,
        KeyCode::KeyP => 0x19,
        KeyCode::BracketLeft => 0x1A,
        KeyCode::BracketRight => 0x1B,
        KeyCode::ControlLeft => 0x1D,
        KeyCode::KeyA => 0x1E,
        KeyCode::KeyS => 0x1F,
        KeyCode::KeyD => 0x20,
        KeyCode::KeyF => 0x21,
        KeyCode::KeyG => 0x22,
        KeyCode::KeyH => 0x23,
        KeyCode::KeyJ => 0x24,
        KeyCode::KeyK => 0x25,
        KeyCode::KeyL => 0x26,
        KeyCode::Semicolon => 0x27,
        KeyCode::Quote => 0x28,
        KeyCode::Backquote => 0x29,
        KeyCode::ShiftLeft => 0x2A,
        KeyCode::Backslash => 0x2B,
        KeyCode::KeyZ => 0x2C,
        KeyCode::KeyX => 0x2D,
        KeyCode::KeyC => 0x2E,
        KeyCode::KeyV => 0x2F,
        KeyCode::KeyB => 0x30,
        KeyCode::KeyN => 0x31,
        KeyCode::KeyM => 0x32,
        KeyCode::Comma => 0x33,
        KeyCode::Period => 0x34,
        KeyCode::Slash => 0x35,
        KeyCode::ShiftRight => 0x36,
        KeyCode::AltLeft => 0x38,
        KeyCode::Space => 0x39,
        KeyCode::CapsLock => 0x3A,
        KeyCode::F1 => 0x3B,
        KeyCode::F2 => 0x3C,
        KeyCode::F3 => 0x3D,
        KeyCode::F4 => 0x3E,
        KeyCode::F5 => 0x3F,
        KeyCode::F6 => 0x40,
        KeyCode::F7 => 0x41,
        KeyCode::F8 => 0x42,
        KeyCode::F9 => 0x43,
        KeyCode::F10 => 0x44,
        KeyCode::F11 => 0x57,
        KeyCode::F12 => 0x58,
        KeyCode::ControlRight => 0x9D,
        KeyCode::AltRight => 0xB8,
        KeyCode::Home => 0xC7,
        KeyCode::ArrowUp => 0xC8,
        KeyCode::PageUp => 0xC9,
        KeyCode::ArrowLeft => 0xCB,
        KeyCode::ArrowRight => 0xCD,
        KeyCode::End => 0xCF,
        KeyCode::ArrowDown => 0xD0,
        KeyCode::PageDown => 0xD1,
        KeyCode::Insert => 0xD2,
        KeyCode::Delete => 0xD3,
        _ => return None,
    })
}

/// Map a Bevy `MouseButton` to its DirectX/xNVSE mouse button code (`256..=260`, matching
/// `crate::script_input::MOUSE_BASE` / GECK wiki `Template:DirectX Scancodes`) [design].
pub fn mouse_button_to_dx_scancode(btn: MouseButton) -> Option<u32> {
    Some(match btn {
        MouseButton::Left => 256,
        MouseButton::Right => 257,
        MouseButton::Middle => 258,
        MouseButton::Back => 259,
        MouseButton::Forward => 260,
        _ => return None,
    })
}

/// Format a DirectInput/NVSE keybind scancode as a human-readable key name using NVForever's
/// `fnv_script::keys::key_name` table, with friendly fallbacks for mouse/wheel codes [design].
pub fn format_dx_key(code: u32) -> String {
    if code == 0 {
        return "-".into();
    }
    let known = fnv_script::keys::key_name(i64::from(code));
    if !known.is_empty() {
        return known.to_owned();
    }
    match code {
        256 => "Mouse 1".into(),
        257 => "Mouse 2".into(),
        258 => "Mouse 3".into(),
        259 => "Mouse 4".into(),
        260 => "Mouse 5".into(),
        264 => "Wheel Up".into(),
        265 => "Wheel Down".into(),
        _ => format!("DX 0x{code:02X}"),
    }
}

fn format_json_value(opt: &McmJsonOption, val: f64, multi: Option<[f64; 3]>) -> String {
    match opt.kind {
        McmOptionType::Toggle => tr(if val != 0.0 { "On" } else { "Off" }).to_owned(),
        McmOptionType::Checkbox => if val != 0.0 { "[X]".into() } else { "[ ]".into() },
        McmOptionType::ChoiceList | McmOptionType::Text => {
            if !opt.strings.is_empty() {
                let idx = val.round().max(0.0) as usize;
                opt.strings.get(idx).cloned().unwrap_or_else(|| format!("{idx}"))
            } else if opt.kind == McmOptionType::Text {
                String::new()
            } else {
                format!("{}", val.round() as i64)
            }
        }
        McmOptionType::ScaleInt | McmOptionType::ScaleFloat => {
            let dec = opt.scale.as_ref().map_or(0, |s| s.decimals);
            let s = if dec == 0 {
                format!("{}", val.round() as i64)
            } else {
                format!("{:.*}", dec as usize, val)
            };
            if opt.suffix.is_empty() { s } else { format!("{s}{}", opt.suffix) }
        }
        McmOptionType::MultiScale => {
            let vals = multi.unwrap_or([val, 0.0, 0.0]);
            let count = opt.channel_count();
            let parts: Vec<String> = (0..count)
                .map(|i| {
                    let dec = opt.scale_for_channel(i).decimals;
                    if dec == 0 {
                        format!("{}", vals[i].round() as i64)
                    } else {
                        format!("{:.*}", dec as usize, vals[i])
                    }
                })
                .collect();
            let joined = parts.join(" / ");
            if opt.suffix.is_empty() { joined } else { format!("{joined}{}", opt.suffix) }
        }
        McmOptionType::Color => {
            let rgb = json_option_rgb(opt, val, multi);
            format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
        }
        McmOptionType::Keybind => format_dx_key(val.round().max(0.0) as u32),
        McmOptionType::Action => format!("[{}]", tr("Activate")),
        McmOptionType::Header | McmOptionType::Spacer => String::new(),
    }
}

fn json_option_rgb(opt: &McmJsonOption, val: f64, multi: Option<[f64; 3]>) -> [u8; 3] {
    if let Some(m) = multi {
        return [
            m[0].clamp(0.0, 255.0).round() as u8,
            m[1].clamp(0.0, 255.0).round() as u8,
            m[2].clamp(0.0, 255.0).round() as u8,
        ];
    }
    if opt.vars.len() < 3 {
        if let Some((r, g, b)) = fnv_game::mcm_driver::decode_mcm_rgb(val) {
            return [r, g, b];
        }
    }
    [0, 0, 0]
}

/// Shared selection helper used by both keyboard and pointer handlers [design].
fn select_mod_at(state: &mut NativeMcmState, idx: usize, game: Option<&mut fnv_game::Game<'_>>) {
    if idx >= state.mods.len() {
        return;
    }
    state.selected_mod = idx;
    state.selected_option = 0;
    state.option_scroll = 0;
    state.selected_submenu = 0;
    let visible_mods = state.filtered_mod_indices();
    let sel_pos = visible_mods.iter().position(|&i| i == idx).unwrap_or(0);
    adjust_scroll(&mut state.mod_scroll, sel_pos, visible_mods.len(), rail_visible_rows());
    if let Some(ModSource::LegacyMcm { mod_index, mod_index2, .. }) = state.mods.get(idx) {
        if let Some(g) = game {
            McmDriver::select_mod_menu(g, *mod_index, *mod_index2, 0);
        }
    }
}

/// Build the ordered `(sub_menu_id, label)` tab list for a legacy MCM mod.
/// Whenever at least one enabled submenu is registered (`SubMenu1..10`, `_enable != 0`),
/// Tab 0 explicitly represents the main page (`_ActiveSubMenu == 0`) followed by every
/// enabled submenu (preserving actual submenu IDs) so disabled submenus are never selectable
/// while a sole enabled submenu stays reachable [design].
pub fn legacy_submenu_tabs(state: &NativeMcmState) -> Vec<(u8, String)> {
    let enabled_subs: Vec<_> = state
        .legacy_snapshot
        .sub_menus
        .iter()
        .filter(|sm| sm.enabled)
        .collect();
    if enabled_subs.is_empty() {
        return Vec::new();
    }
    let main_title = state
        .mods
        .get(state.selected_mod)
        .map(|m| m.display_name().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "#0".into());
    let mut tabs = Vec::with_capacity(enabled_subs.len() + 1);
    tabs.push((0, main_title));
    for sm in enabled_subs {
        let label = if sm.title.is_empty() {
            format!("#{}", sm.id)
        } else {
            sm.title.clone()
        };
        tabs.push((sm.id, label));
    }
    tabs
}

/// Normalize a menu XML image filename (e.g. `interface\art\icon.dds` or
/// `textures\interface\art\icon.dds`) for [`crate::interface::Pictures::picture`], which
/// resolves relative to `textures\` and shared/named atlases [design].
pub fn normalize_interface_picture_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['\\', '/']);
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("textures\\") || lower.starts_with("textures/") {
        trimmed[9..].replace('/', "\\")
    } else {
        trimmed.replace('/', "\\")
    }
}

/// Shared submenu selection helper used by both keyboard and pointer handlers [design].
fn select_submenu_at(state: &mut NativeMcmState, tab_idx: usize, game: Option<&mut fnv_game::Game<'_>>) {
    state.selected_submenu = tab_idx;
    state.selected_option = 0;
    state.option_scroll = 0;
    if let Some(ModSource::LegacyMcm { mod_index, mod_index2, .. }) = state.mods.get(state.selected_mod) {
        let tabs = legacy_submenu_tabs(state);
        if let Some(&(sub_id, _)) = tabs.get(tab_idx) {
            if let Some(g) = game {
                McmDriver::select_mod_menu(g, *mod_index, *mod_index2, sub_id);
            }
        }
    }
}

/// Reset the active mod/submenu to defaults across all three backends (Legacy MCM, JSON, Code Mod) [design].
fn reset_active_defaults(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    launch: Option<&Launch>,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    match state.mods.get(state.selected_mod).cloned() {
        Some(ModSource::LegacyMcm { .. }) => {
            if let Some(g) = game {
                McmDriver::request_defaults(g);
            }
        }
        Some(ModSource::McmJson { json_index, .. }) => {
            let config_dir = state.config_dir(cfg);
            let fallback_config_dir = state.fallback_config_dir(cfg);
            if let (Some(g), Some(jm)) = (game, state.json_mods.get(json_index).cloned()) {
                if let Some((sm_idx, _)) = active_json_submenu(&jm, state.selected_submenu) {
                    mcm_json::reset_mod_submenu_defaults_with_fallback(
                        g,
                        &jm,
                        sm_idx,
                        config_dir.as_deref(),
                        fallback_config_dir.as_deref(),
                        &mut state.ini_cache,
                    );
                }
            }
        }
        Some(ModSource::CodeMod { id, .. }) => {
            if let Some(launch) = launch {
                if launch.0.can_configure(&id) {
                    if let Some(schema) = launch.0.schema_view(&id) {
                        for (key, setting) in &schema.keys {
                            let val = match &setting.default {
                                ConfigValue::Bool(b) => b.to_string(),
                                ConfigValue::Int(i) => i.to_string(),
                                ConfigValue::Float(f) => f.to_string(),
                                ConfigValue::Text(s) => s.clone(),
                            };
                            codemod_settings::queue_config(commands, id.clone(), key.clone(), val);
                        }
                    }
                }
            }
        }
        None => {}
    }
}

/// Single shared activation routine used by BOTH keyboard (`Enter`/`Space`) and pointer
/// (`NativeMcmButton::OptionRow`) across all three backends (Legacy MCM, JSON Extender,
/// and WASM Code Mods) [design].
pub(super) fn activate_selected_option(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    launch: Option<&Launch>,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    let config_dir = state.config_dir(cfg);
    let fallback_config_dir = state.fallback_config_dir(cfg);
    let active = state.mods.get(state.selected_mod).cloned();
    match active {
        Some(ModSource::LegacyMcm { .. }) => {
            if let Some(opt) = state.legacy_snapshot.options.get(state.selected_option) {
                if !opt.enabled {
                    return;
                }
                if let Some(g) = game {
                    McmDriver::hover_option(g, opt.id);
                    McmDriver::activate_option(g, opt.id);
                }
            }
        }
        Some(ModSource::McmJson { json_index, .. }) => {
            if let Some(jm) = state.json_mods.get(json_index).cloned() {
                if let Some((sm_idx, sm)) = active_json_submenu(&jm, state.selected_submenu) {
                    if let Some(opt) = sm.options.get(state.selected_option) {
                        if !opt.enabled {
                            return;
                        }
                        let cur = game
                            .as_deref()
                            .map(|g| {
                                mcm_json::read_option_value_cached_with_fallback(
                                    g,
                                    jm.save_file.as_deref(),
                                    opt,
                                    config_dir.as_deref(),
                                    fallback_config_dir.as_deref(),
                                    &mut state.ini_cache,
                                )
                            })
                            .unwrap_or(0.0);
                        match opt.kind {
                            McmOptionType::Toggle | McmOptionType::Checkbox => {
                                let next = if cur != 0.0 { 0.0 } else { 1.0 };
                                if let Some(g) = game {
                                    mcm_json::write_mod_option_value_cached_with_fallback(
                                        g,
                                        &jm,
                                        opt,
                                        next,
                                        config_dir.as_deref(),
                                        fallback_config_dir.as_deref(),
                                        &mut state.ini_cache,
                                    );
                                }
                            }
                            McmOptionType::Action => {
                                if let Some(g) = game {
                                    mcm_json::write_mod_option_value_cached_with_fallback(
                                        g,
                                        &jm,
                                        opt,
                                        1.0,
                                        config_dir.as_deref(),
                                        fallback_config_dir.as_deref(),
                                        &mut state.ini_cache,
                                    );
                                }
                            }
                            McmOptionType::ScaleInt | McmOptionType::ScaleFloat => {
                                let sc = opt.scale.clone().unwrap_or_default();
                                if let Some(draft) = ScaleDraft::try_from_json_with_default(
                                    &opt.title,
                                    &opt.suffix,
                                    &sc,
                                    cur,
                                    (json_index, sm_idx, state.selected_option),
                                    opt.explicit_default(),
                                ) {
                                    state.scale_draft = Some(draft);
                                    state.focus = NativeMcmFocus::ScaleModal;
                                }
                            }
                            McmOptionType::MultiScale => {
                                let cur_vals = game
                                    .as_deref()
                                    .map(|g| {
                                        mcm_json::read_option_values_cached_with_fallback(
                                            g,
                                            jm.save_file.as_deref(),
                                            opt,
                                            config_dir.as_deref(),
                                            fallback_config_dir.as_deref(),
                                            &mut state.ini_cache,
                                        )
                                    })
                                    .unwrap_or([cur, 0.0, 0.0]);
                                if let Some(draft) = ScaleDraft::try_from_json_multi(
                                    opt,
                                    cur_vals,
                                    (json_index, sm_idx, state.selected_option),
                                ) {
                                    state.scale_draft = Some(draft);
                                    state.focus = NativeMcmFocus::ScaleModal;
                                }
                            }
                            McmOptionType::Color => {
                                let cur_vals = game
                                    .as_deref()
                                    .map(|g| {
                                        mcm_json::read_option_values_cached_with_fallback(
                                            g,
                                            jm.save_file.as_deref(),
                                            opt,
                                            config_dir.as_deref(),
                                            fallback_config_dir.as_deref(),
                                            &mut state.ini_cache,
                                        )
                                    })
                                    .unwrap_or([255.0, 182.0, 66.0]);
                                let default_rgb = opt.explicit_channel_defaults().map(|d| [
                                    d[0].map(|v| v.clamp(0.0, 255.0).round() as u8),
                                    d[1].map(|v| v.clamp(0.0, 255.0).round() as u8),
                                    d[2].map(|v| v.clamp(0.0, 255.0).round() as u8),
                                ]);
                                let rgb = [
                                    cur_vals[0].clamp(0.0, 255.0).round() as u8,
                                    cur_vals[1].clamp(0.0, 255.0).round() as u8,
                                    cur_vals[2].clamp(0.0, 255.0).round() as u8,
                                ];
                                state.color_draft = Some(ColorDraft {
                                    option_id: 0,
                                    title: opt.title.clone(),
                                    rgb,
                                    initial_rgb: rgb,
                                    active_channel: 0,
                                    default_rgb,
                                    json_target: Some((json_index, sm_idx, state.selected_option)),
                                    awaiting_init: false,
                                    init_wait_frames: 0,
                                    user_edited: false,
                                    awaiting_default: false,
                                    default_wait_frames: 0,
                                    dirty_channels: [false; 3],
                                });
                                state.focus = NativeMcmFocus::ColorModal;
                            }
                            McmOptionType::ChoiceList => {
                                if opt.strings.is_empty() {
                                    return;
                                }
                                let items: Vec<_> = opt
                                    .strings
                                    .iter()
                                    .enumerate()
                                    .map(|(i, s)| ((i + 1) as u8, s.clone(), true))
                                    .collect();
                                let cursor = (cur.round().max(0.0) as usize).min(items.len().saturating_sub(1));
                                let mut scroll = 0;
                                adjust_scroll(&mut scroll, cursor, items.len(), MAX_LIST_ROWS);
                                state.list_draft = Some(ListDraft {
                                    title: opt.title.clone(),
                                    items,
                                    cursor,
                                    scroll,
                                    json_target: Some((json_index, sm_idx, state.selected_option)),
                                    codemod_target: None,
                                });
                                state.focus = NativeMcmFocus::ListModal;
                            }
                            McmOptionType::Text => {
                                if opt.strings.len() == 2 {
                                    let next = if cur.round() as usize == 0 { 1.0 } else { 0.0 };
                                    if let Some(g) = game {
                                        mcm_json::write_option_value_cached_with_fallback(
                                            g,
                                            jm.save_file.as_deref(),
                                            opt,
                                            next,
                                            config_dir.as_deref(),
                                            fallback_config_dir.as_deref(),
                                            &mut state.ini_cache,
                                        );
                                    }
                                } else if opt.strings.len() > 2 {
                                    let items: Vec<_> = opt
                                        .strings
                                        .iter()
                                        .enumerate()
                                        .map(|(i, s)| ((i + 1) as u8, s.clone(), true))
                                        .collect();
                                    let cursor = (cur.round().max(0.0) as usize).min(items.len().saturating_sub(1));
                                    let mut scroll = 0;
                                    adjust_scroll(&mut scroll, cursor, items.len(), MAX_LIST_ROWS);
                                    state.list_draft = Some(ListDraft {
                                        title: opt.title.clone(),
                                        items,
                                        cursor,
                                        scroll,
                                        json_target: Some((json_index, sm_idx, state.selected_option)),
                                        codemod_target: None,
                                    });
                                    state.focus = NativeMcmFocus::ListModal;
                                } else if opt.call.is_some() {
                                    if let Some(g) = game {
                                        mcm_json::write_option_value_cached_with_fallback(
                                            g,
                                            jm.save_file.as_deref(),
                                            opt,
                                            cur,
                                            config_dir.as_deref(),
                                            fallback_config_dir.as_deref(),
                                            &mut state.ini_cache,
                                        );
                                    }
                                }
                            }
                            McmOptionType::Keybind => {
                                state.awaiting_keybind_json =
                                    Some((json_index, sm_idx, state.selected_option));
                                state.focus = NativeMcmFocus::KeybindModal;
                            }
                            McmOptionType::Header | McmOptionType::Spacer => {}
                        }
                    }
                }
            }
        }
        Some(ModSource::CodeMod { id, .. }) => {
            let Some(launch) = launch else { return };
            if !launch.0.can_configure(&id) {
                return;
            }
            let Some(schema) = launch.0.schema_view(&id) else { return };
            let Some((key, setting)) = schema.keys.iter().nth(state.selected_option) else {
                return;
            };
            let title = setting.label.as_deref().unwrap_or(key.as_str());
            let cur = launch.0.configurable_value(&id, key, setting);
            if matches!(setting.default, ConfigValue::Bool(_))
                || matches!(setting.widget, Some(ConfigWidget::Toggle))
            {
                let next = if cur == "true" { "false" } else { "true" }.to_owned();
                codemod_settings::queue_config(commands, id, key.clone(), next);
            } else if let Some(ConfigWidget::Choice(choices)) = &setting.widget {
                if choices.is_empty() {
                    return;
                }
                let items: Vec<_> = choices
                    .iter()
                    .enumerate()
                    .map(|(i, s)| ((i + 1) as u8, s.clone(), true))
                    .collect();
                let cursor = choices.iter().position(|c| c == &cur).unwrap_or(0);
                let mut scroll = 0;
                adjust_scroll(&mut scroll, cursor, items.len(), MAX_LIST_ROWS);
                state.list_draft = Some(ListDraft {
                    title: title.to_owned(),
                    items,
                    cursor,
                    scroll,
                    json_target: None,
                    codemod_target: Some((id, key.clone())),
                });
                state.focus = NativeMcmFocus::ListModal;
            } else if matches!(setting.widget, Some(ConfigWidget::Keybind)) {
                let numeric = matches!(setting.default, ConfigValue::Int(_) | ConfigValue::Float(_));
                state.awaiting_keybind_codemod = Some((id, key.clone(), numeric));
                state.focus = NativeMcmFocus::KeybindModal;
            } else if let Some(draft) = ScaleDraft::try_from_codemod(&id, key, title, setting, &cur) {
                state.scale_draft = Some(draft);
                state.focus = NativeMcmFocus::ScaleModal;
            } else {
                // Text or unbounded Int/Float: open native text editor modal.
                state.text_draft = Some(TextDraft {
                    id,
                    key: key.clone(),
                    title: title.to_owned(),
                    value: cur,
                });
                state.focus = NativeMcmFocus::TextModal;
            }
        }
        None => {}
    }
}

/// Commit the currently open [`ScaleDraft`] across all three backends [design].
fn commit_scale_draft(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    committed: ScaleDraft,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    let config_dir = state.config_dir(cfg);
    let fallback_config_dir = state.fallback_config_dir(cfg);
    if let Some((ji, smi, oi)) = committed.json_target {
        if let (Some(g), Some(jm)) = (game, state.json_mods.get(ji)) {
            if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                let wrote = if committed.multi || opt.kind == McmOptionType::MultiScale {
                    mcm_json::write_mod_option_channels_cached_with_fallback(
                        g,
                        jm,
                        opt,
                        committed.values,
                        committed.dirty_channels,
                        config_dir.as_deref(),
                        fallback_config_dir.as_deref(),
                        &mut state.ini_cache,
                    )
                } else {
                    mcm_json::write_mod_option_value_cached_with_fallback(
                        g,
                        jm,
                        opt,
                        committed.values[0],
                        config_dir.as_deref(),
                        fallback_config_dir.as_deref(),
                        &mut state.ini_cache,
                    )
                };
                if !wrote {
                    warn!(
                        "native mcm: scale option {:?} failed to write one or more requested channels/bindings; keeping modal open",
                        opt.title
                    );
                    state.status_message = Some(trf("Could not save {name}", &[("name", &opt.title)]));
                    state.dragging_slider = None;
                    state.scale_draft = Some(committed);
                    state.focus = NativeMcmFocus::ScaleModal;
                    return;
                }
            }
        }
    } else if let Some(target) = committed.codemod_target {
        let formatted = if target.is_int {
            format!("{}", committed.values[0].round() as i64)
        } else {
            format!("{:.*}", usize::from(committed.decimals[0]), committed.values[0])
        };
        codemod_settings::queue_config(commands, target.id, target.key, formatted);
    } else if let Some(g) = game {
        McmDriver::commit_scale(g, committed.values, committed.multi);
    }
    state.status_message = None;
    state.dragging_slider = None;
    state.focus = NativeMcmFocus::Options;
}

/// Commit the currently open [`ColorDraft`] across Legacy MCM and JSON Extender [design].
fn commit_color_draft(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    committed: ColorDraft,
    game: Option<&mut fnv_game::Game<'_>>,
) {
    let config_dir = state.config_dir(cfg);
    let fallback_config_dir = state.fallback_config_dir(cfg);
    if let Some((ji, smi, oi)) = committed.json_target {
        if let (Some(g), Some(jm)) = (game, state.json_mods.get(ji)) {
            if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                let mask = if opt.vars.len() == 3 { committed.dirty_channels } else { [true; 3] };
                let wrote = mcm_json::write_mod_option_channels_cached_with_fallback(
                    g,
                    jm,
                    opt,
                    [
                        f64::from(committed.rgb[0]),
                        f64::from(committed.rgb[1]),
                        f64::from(committed.rgb[2]),
                    ],
                    mask,
                    config_dir.as_deref(),
                    fallback_config_dir.as_deref(),
                    &mut state.ini_cache,
                );
                if !wrote {
                    warn!(
                        "native mcm: color option {:?} failed to write one or more requested channels/bindings; keeping modal open",
                        opt.title
                    );
                    state.status_message = Some(trf("Could not save {name}", &[("name", &opt.title)]));
                    state.dragging_slider = None;
                    state.color_draft = Some(committed);
                    state.focus = NativeMcmFocus::ColorModal;
                    return;
                }
            }
        }
    } else if let Some(g) = game {
        McmDriver::commit_color(g, committed.rgb);
    }
    state.status_message = None;
    state.dragging_slider = None;
    state.focus = NativeMcmFocus::Options;
}

/// Commit a captured DirectInput key/mouse/wheel scancode across all three backends [design].
fn commit_keybind_scancode(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    dx: u32,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    let config_dir = state.config_dir(cfg);
    let fallback_config_dir = state.fallback_config_dir(cfg);
    if let Some((ji, smi, oi)) = state.awaiting_keybind_json.take() {
        if let (Some(g), Some(jm)) = (game, state.json_mods.get(ji)) {
            if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                let wrote = mcm_json::write_mod_option_value_cached_with_fallback(
                    g,
                    jm,
                    opt,
                    f64::from(dx),
                    config_dir.as_deref(),
                    fallback_config_dir.as_deref(),
                    &mut state.ini_cache,
                );
                if !wrote {
                    warn!(
                        "native mcm: keybind option {:?} rejected write across all bindings; keeping modal open",
                        opt.title
                    );
                    state.status_message = Some(trf("Could not save {name}", &[("name", &opt.title)]));
                    state.awaiting_keybind_json = Some((ji, smi, oi));
                    state.focus = NativeMcmFocus::KeybindModal;
                    return;
                }
            }
        }
    } else if let Some((id, key, numeric)) = state.awaiting_keybind_codemod.take() {
        let val = if numeric {
            dx.to_string()
        } else {
            format!("0x{dx:02X}")
        };
        codemod_settings::queue_config(commands, id, key, val);
    } else if let Some(g) = game {
        McmDriver::commit_keybind(g, dx);
    }
    state.status_message = None;
    state.focus = NativeMcmFocus::Options;
}

/// Cancel whichever modal is currently open without committing changes [design].
fn cancel_active_modal(state: &mut NativeMcmState, game: Option<&mut fnv_game::Game<'_>>) {
    state.dragging_slider = None;
    state.status_message = None;
    match state.focus {
        NativeMcmFocus::ScaleModal => {
            if state
                .scale_draft
                .as_ref()
                .is_some_and(|d| d.json_target.is_none() && d.codemod_target.is_none())
            {
                if let Some(g) = game {
                    McmDriver::cancel_scale(g);
                }
            }
            state.scale_draft = None;
            state.focus = NativeMcmFocus::Options;
        }
        NativeMcmFocus::ColorModal => {
            if state.color_draft.as_ref().is_some_and(|d| d.json_target.is_none()) {
                if let Some(g) = game {
                    McmDriver::cancel_color(g);
                }
            }
            state.color_draft = None;
            state.focus = NativeMcmFocus::Options;
        }
        NativeMcmFocus::ListModal => {
            if state
                .list_draft
                .as_ref()
                .is_some_and(|d| d.json_target.is_none() && d.codemod_target.is_none())
            {
                if let Some(g) = game {
                    McmDriver::cancel_list(g);
                }
            }
            state.list_draft = None;
            state.focus = NativeMcmFocus::Options;
        }
        NativeMcmFocus::KeybindModal => {
            if state.awaiting_keybind_json.is_none() && state.awaiting_keybind_codemod.is_none() {
                if let Some(g) = game {
                    McmDriver::cancel_keybind(g);
                }
            }
            state.awaiting_keybind_json = None;
            state.awaiting_keybind_codemod = None;
            state.focus = NativeMcmFocus::Options;
        }
        NativeMcmFocus::TextModal => {
            state.text_draft = None;
            state.focus = NativeMcmFocus::Options;
        }
        _ => {}
    }
}

/// Commit the currently open [`ListDraft`] at `draft.cursor` across all three backends [design].
fn commit_list_draft(
    cfg: &NativeMcmConfig,
    state: &mut NativeMcmState,
    draft: ListDraft,
    game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) {
    if let Some((item_id, text, _)) = draft.items.get(draft.cursor) {
        if let Some((ji, smi, oi)) = draft.json_target {
            let config_dir = state.config_dir(cfg);
            let fallback_config_dir = state.fallback_config_dir(cfg);
            if let (Some(g), Some(jm)) = (game, state.json_mods.get(ji)) {
                if let Some(opt) = jm.submenus.get(smi).and_then(|sm| sm.options.get(oi)) {
                    let wrote = mcm_json::write_mod_option_value_cached_with_fallback(
                        g,
                        jm,
                        opt,
                        f64::from(draft.cursor as u32),
                        config_dir.as_deref(),
                        fallback_config_dir.as_deref(),
                        &mut state.ini_cache,
                    );
                    if !wrote {
                        warn!(
                            "native mcm: list option {:?} rejected write across all bindings; keeping modal open",
                            opt.title
                        );
                        state.status_message = Some(trf("Could not save {name}", &[("name", &opt.title)]));
                        state.list_draft = Some(draft);
                        state.focus = NativeMcmFocus::ListModal;
                        return;
                    }
                }
            }
        } else if let Some((id, key)) = draft.codemod_target {
            codemod_settings::queue_config(commands, id, key, text.clone());
        } else if let Some(g) = game {
            McmDriver::commit_list(g, *item_id);
        }
    }
    state.status_message = None;
    state.focus = NativeMcmFocus::Options;
}

/// Spawn a compact scrollable submenu tab strip centered around `active_tab` so all 10+
/// submenus remain reachable by mouse and keyboard [design].
fn draw_submenu_tabs(
    root: &mut ChildSpawnerCommands,
    f: &Faces,
    pane_left: f32,
    top: f32,
    pane_w: f32,
    titles: &[String],
    active_tab: usize,
) {
    if titles.len() <= 1 {
        return;
    }
    let widths: Vec<f32> = titles
        .iter()
        .map(|t| (f.small.font.width(t) + 20.0).clamp(64.0, 175.0))
        .collect();
    // Pick a contiguous window containing `active_tab` that fits inside `pane_w`.
    let active = active_tab.min(titles.len() - 1);
    let mut start = active;
    let mut end = active + 1;
    let mut used = widths[active];
    loop {
        let mut expanded = false;
        if end < titles.len() && used + 8.0 + widths[end] <= pane_w {
            used += 8.0 + widths[end];
            end += 1;
            expanded = true;
        }
        if start > 0 && used + 8.0 + widths[start - 1] <= pane_w {
            start -= 1;
            used += 8.0 + widths[start];
            expanded = true;
        }
        if !expanded {
            break;
        }
    }
    let mut x = pane_left;
    for tab_i in start..end {
        let tw = widths[tab_i];
        let is_active = tab_i == active;
        let label = fit_text(|t| f.small.font.width(t), &titles[tab_i], (tw - 14.0).max(1.0));
        root.spawn((
            Button,
            NativeMcmButton::SubMenuTab(tab_i),
            boxed(from_middle(x, top, tw, OPTION_ROW - 4.0), is_active),
        ))
        .with_children(|r| {
            sm_text(
                r,
                &f.small,
                &label,
                8.0,
                BASE - 4.0,
                color(if is_active { Shade::Bright } else { Shade::Dim }),
            );
        });
        x += tw + 8.0;
    }
}

/// Spawn an inline bordered RGB color swatch inside an option row [design].
fn spawn_inline_swatch(r: &mut ChildSpawnerCommands, x: f32, rgb: [u8; 3]) {
    let (border, _) = highlight_colors();
    r.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: u(x),
            top: u((OPTION_ROW - 20.0) / 2.0),
            width: u(22.0),
            height: u(20.0),
            border: UiRect::all(u(1.0)),
            ..default()
        },
        BackgroundColor(Color::srgb_u8(rgb[0], rgb[1], rgb[2])),
        BorderColor::all(border),
        Pickable::IGNORE,
    ));
}

/// Render the native two-pane Mods page (`Page::Mods`) when `NativeMcmConfig::enabled == true`.
pub(super) fn draw(
    root: &mut ChildSpawnerCommands,
    f: &Faces,
    lb: ListBox,
    state: &NativeMcmState,
    launch: Option<&Launch>,
    json_values: &[(usize, f64)],
    textures: &std::collections::HashMap<String, crate::interface::Picture>,
) {
    let rail_w = 290.0_f32.min(lb.width * 0.34);
    let gap = 18.0;
    let pane_left = lb.left + rail_w + gap;
    let pane_w = (lb.width - rail_w - gap).max(200.0);
    let top = 72.0;

    // Header bar with title + clickable [Defaults] and [Back] buttons
    let back_w = (f.small.font.width(tr("Back")) + 24.0).clamp(72.0, 140.0);
    let def_w = (f.small.font.width(tr("Defaults")) + 24.0).clamp(88.0, 170.0);
    let back_x = lb.left + lb.width - back_w;
    let def_x = back_x - def_w - 10.0;
    let header_banner = matches!(state.mods.get(state.selected_mod), Some(ModSource::LegacyMcm { .. }))
        .then(|| state.legacy_snapshot.banner_image.as_deref())
        .flatten()
        .map(normalize_interface_picture_path)
        .and_then(|k| textures.get(&k).cloned());
    let title_right = if header_banner.is_some() && !state.legacy_snapshot.options.is_empty() {
        def_x - 46.0
    } else {
        def_x
    };
    root.spawn(from_middle(lb.left, 24.0, lb.width, 40.0)).with_children(|r| {
        let count_str = state.mods.len().to_string();
        let heading = trf("Mod Configuration ({count})", &[("count", &count_str)]);
        let clipped = fit_text(|t| f.title.font.width(t), &heading, (title_right - lb.left - 16.0).max(120.0));
        sm_text(r, &f.title, &clipped, 8.0, crate::start_menu::entry_base(&f.title), color(Shade::Bright));
    });
    if let Some((banner_tex, banner_rect)) = header_banner.as_ref().filter(|_| !state.legacy_snapshot.options.is_empty()) {
        root.spawn((
            from_middle(def_x - 44.0, 26.0, 34.0, 34.0),
            ImageNode { image: banner_tex.clone(), rect: *banner_rect, ..default() },
            Pickable::IGNORE,
        ));
    }
    if !state.mods.is_empty() {
        root.spawn((
            Button,
            NativeMcmButton::Defaults,
            boxed(from_middle(def_x, 26.0, def_w, 34.0), false),
        ))
        .with_children(|r| {
            let lbl = tr("Defaults");
            let tw = f.small.font.width(lbl);
            sm_text(r, &f.small, lbl, (def_w - tw) / 2.0, 23.0, color(Shade::Bright));
        });
    }
    root.spawn((
        Button,
        NativeMcmButton::Back,
        boxed(from_middle(back_x, 26.0, back_w, 34.0), false),
    ))
    .with_children(|r| {
        let lbl = tr("Back");
        let tw = f.small.font.width(lbl);
        sm_text(r, &f.small, lbl, (back_w - tw) / 2.0, 23.0, color(Shade::Bright));
    });

    // Left rail search bar (click or press `/` to filter mods live)
    let search_active = state.focus == NativeMcmFocus::Search;
    let search_text = if state.search.is_empty() && !search_active {
        format!("/ {}", tr("Search"))
    } else if search_active {
        format!("{}|", state.search)
    } else {
        state.search.clone()
    };
    root.spawn((
        Button,
        NativeMcmButton::SearchBox,
        boxed(from_middle(lb.left, top, rail_w, OPTION_ROW - 4.0), search_active),
    ))
    .with_children(|r| {
        let shade = if search_active || !state.search.is_empty() { Shade::Bright } else { Shade::Dim };
        let clipped = fit_text(|t| f.small.font.width(t), &search_text, (rail_w - 16.0).max(1.0));
        sm_text(r, &f.small, &clipped, 8.0, BASE - 4.0, color(shade));
    });

    // Left rail: unified list of Legacy MCM + MCM Extender JSON + Code Mods
    let rail_top = top + OPTION_ROW + 2.0;
    let rail_visible = rail_visible_rows();
    let visible_mods = state.filtered_mod_indices();
    let mod_scroll = state
        .mod_scroll
        .min(visible_mods.len().saturating_sub(rail_visible));
    for (row_idx, &mod_i) in visible_mods
        .iter()
        .skip(mod_scroll)
        .take(rail_visible)
        .enumerate()
    {
        let m = &state.mods[mod_i];
        let y = rail_top + row_idx as f32 * OPTION_ROW;
        let selected = mod_i == state.selected_mod;
        let lit = selected && state.focus == NativeMcmFocus::ModRail;
        let label = fit_text(|t| f.entry.font.width(t), m.display_name(), rail_w - 86.0);
        let tag = format!("[{}]", m.tag());
        root.spawn((Button, NativeMcmButton::ModRow(mod_i), boxed(from_middle(lb.left, y, rail_w, OPTION_ROW), lit)))
            .with_children(|r| {
                let shade = if selected { Shade::Bright } else { Shade::Dim };
                sm_text(r, &f.entry, &label, 8.0, BASE, color(shade));
                let tw = f.small.font.width(&tag);
                sm_text(r, &f.small, &tag, rail_w - tw - 8.0, BASE, color(Shade::Dim));
            });
    }

    // Right pane: options for the currently selected mod (1- or 2-column layout with scrolling)
    let mut info_line = String::new();
    let vis_opt_rows = state.visible_option_rows();
    if let Some(active) = state.mods.get(state.selected_mod) {
        match active {
            ModSource::LegacyMcm { .. } => {
                info_line = state.legacy_snapshot.info_text.clone();
                let mut opts_top = top;
                let legacy_tabs = legacy_submenu_tabs(state);
                if legacy_tabs.len() > 1 {
                    let tab_titles: Vec<String> = legacy_tabs.iter().map(|(_, t)| t.clone()).collect();
                    let active_tab = legacy_tabs
                        .iter()
                        .position(|(id, _)| *id == state.legacy_snapshot.active_sub_menu)
                        .unwrap_or_else(|| state.selected_submenu.min(legacy_tabs.len() - 1));
                    draw_submenu_tabs(root, f, pane_left, top, pane_w, &tab_titles, active_tab);
                    opts_top = top + OPTION_ROW + 6.0;
                }
                if state.legacy_snapshot.options.is_empty() {
                    if let Some((banner_tex, banner_rect)) = header_banner {
                        root.spawn((
                            from_middle(pane_left + 16.0, opts_top + 12.0, (pane_w - 32.0).max(64.0), 220.0),
                            ImageNode { image: banner_tex, rect: banner_rect, ..default() },
                            Pickable::IGNORE,
                        ));
                    }
                }
                let cols = usize::from(state.legacy_snapshot.columns.clamp(1, 2));
                let col_gap = 12.0;
                let col_w = if cols == 2 { (pane_w - col_gap) / 2.0 } else { pane_w };
                let (scroll_row, single_scroll) = if cols == 2 {
                    let total_rows = state
                        .legacy_snapshot
                        .options
                        .iter()
                        .map(|o| usize::from(o.id.saturating_sub(1)) / 2 + 1)
                        .max()
                        .unwrap_or(0);
                    ((state.option_scroll / 2).min(total_rows.saturating_sub(vis_opt_rows)), 0)
                } else {
                    (0, state.option_scroll.min(state.legacy_snapshot.options.len().saturating_sub(vis_opt_rows)))
                };
                for (i, opt) in state.legacy_snapshot.options.iter().enumerate() {
                    let (col, vis_row) = if cols == 2 {
                        let slot = usize::from(opt.id.saturating_sub(1));
                        let row = slot / 2;
                        if row < scroll_row || row >= scroll_row + vis_opt_rows {
                            continue;
                        }
                        (slot % 2, row - scroll_row)
                    } else {
                        if i < single_scroll || i >= single_scroll + vis_opt_rows {
                            continue;
                        }
                        (0, i - single_scroll)
                    };
                    let x = pane_left + col as f32 * (col_w + col_gap);
                    let y = opts_top + vis_row as f32 * OPTION_ROW;
                    let selected = state.focus == NativeMcmFocus::Options && i == state.selected_option;
                    let value = match opt.kind {
                        McmOptionType::Header | McmOptionType::Spacer => String::new(),
                        McmOptionType::Toggle => {
                            if opt.value_num != 0.0 { opt.text_on.clone() } else { opt.text_off.clone() }
                        }
                        McmOptionType::Action => {
                            // Legacy MCM `_type == 6` is a custom-label toggle (§2.3).
                            // Numeric `_value` ("0"/"1") renders via `_textOff`/`_textOn`;
                            // explicit non-numeric formatted display text stays verbatim.
                            if !opt.value_text.is_empty() && opt.value_text.trim().parse::<f64>().is_err() {
                                opt.value_text.clone()
                            } else if opt.value_num != 0.0 {
                                opt.text_on.clone()
                            } else {
                                opt.text_off.clone()
                            }
                        }
                        McmOptionType::Checkbox => {
                            if opt.value_num != 0.0 { "[X]".into() } else { "[ ]".into() }
                        }
                        McmOptionType::Keybind => {
                            if !opt.value_text.is_empty() && opt.value_text.trim().parse::<f64>().is_err() {
                                opt.value_text.clone()
                            } else {
                                format_dx_key(opt.value_num.round().max(0.0) as u32)
                            }
                        }
                        McmOptionType::Color => {
                            let rgb = opt.color_values.unwrap_or([0, 0, 0]);
                            format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
                        }
                        _ => {
                            let core = if !opt.value_text.is_empty() {
                                opt.value_text.clone()
                            } else {
                                format!("{}", opt.value_num)
                            };
                            format!("{}{}{}", opt.prefix, core, opt.suffix)
                        }
                    };
                    let swatch_rgb = (opt.kind == McmOptionType::Color)
                        .then(|| opt.color_values.unwrap_or([0, 0, 0]));
                    let opt_tex = opt
                        .image
                        .as_deref()
                        .map(normalize_interface_picture_path)
                        .and_then(|k| textures.get(&k).cloned());
                    let shade = if opt.enabled && !opt.visible_disabled { Shade::Bright } else { Shade::Dim };
                    let indent = f32::from(opt.indent) * 14.0;
                    let img_shift = if opt_tex.is_some() { 30.0 } else { 0.0 };
                    let val_reserve = if swatch_rgb.is_some() { 116.0 } else { col_w * 0.28 };
                    let label = fit_text(|t| f.entry.font.width(t), &opt.title, (col_w - val_reserve - indent - img_shift - 16.0).max(40.0));
                    root.spawn((Button, NativeMcmButton::OptionRow(i), boxed(from_middle(x, y, col_w, OPTION_ROW), selected)))
                        .with_children(|r| {
                            if let Some((tex, rect)) = opt_tex {
                                r.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: u(10.0 + indent),
                                        top: u((OPTION_ROW - 24.0) / 2.0),
                                        width: u(24.0),
                                        height: u(24.0),
                                        ..default()
                                    },
                                    ImageNode { image: tex, rect, ..default() },
                                    Pickable::IGNORE,
                                ));
                            }
                            sm_text(r, &f.entry, &label, 10.0 + indent + img_shift, BASE, color(shade));
                            if let Some(rgb) = swatch_rgb {
                                let vw = f.entry.font.width(&value);
                                spawn_inline_swatch(r, col_w - vw - 40.0, rgb);
                            }
                            if !value.is_empty() {
                                let vw = f.entry.font.width(&value);
                                sm_text(r, &f.entry, &value, col_w - vw - 10.0, BASE, color(shade));
                            }
                        });
                }
            }
            ModSource::McmJson { json_index, .. } => {
                if let Some(jm) = state.json_mods.get(*json_index) {
                    let tabs = editable_json_submenus(jm);
                    let active_tab = state.selected_submenu.min(tabs.len().saturating_sub(1));
                    let mut opts_top = top;
                    if tabs.len() > 1 {
                        let tab_titles: Vec<String> = tabs
                            .iter()
                            .enumerate()
                            .map(|(tab_i, (_, sm))| {
                                if sm.list_title.is_empty() {
                                    format!("#{}", tab_i + 1)
                                } else {
                                    sm.list_title.clone()
                                }
                            })
                            .collect();
                        draw_submenu_tabs(root, f, pane_left, top, pane_w, &tab_titles, active_tab);
                        opts_top = top + OPTION_ROW + 6.0;
                    }
                    if let Some((_, sm)) = tabs.get(active_tab) {
                        if let Some(opt) = sm.options.get(state.selected_option) {
                            info_line = opt.mouse.clone();
                        }
                        let cols = usize::from(sm.columns.clamp(1, 2));
                        let col_gap = 12.0;
                        let col_w = if cols == 2 { (pane_w - col_gap) / 2.0 } else { pane_w };
                        let vis_slots = vis_opt_rows * cols;
                        let scroll = if cols == 2 {
                            let total_rows = sm.options.len().div_ceil(2);
                            let scroll_row = (state.option_scroll / 2)
                                .min(total_rows.saturating_sub(vis_opt_rows));
                            scroll_row * 2
                        } else {
                            state.option_scroll.min(sm.options.len().saturating_sub(vis_opt_rows))
                        };
                        for (vis_idx, (i, opt)) in sm
                            .options
                            .iter()
                            .enumerate()
                            .skip(scroll)
                            .take(vis_slots)
                            .enumerate()
                        {
                            let col = vis_idx % cols;
                            let row = vis_idx / cols;
                            let x = pane_left + col as f32 * (col_w + col_gap);
                            let y = opts_top + row as f32 * OPTION_ROW;
                            let selected = state.focus == NativeMcmFocus::Options && i == state.selected_option;
                            let val = json_values.iter().find(|(k, _)| *k == i).map_or(0.0, |(_, v)| *v);
                            let multi = state.active_json_multi.iter().find(|(k, _)| *k == i).map(|(_, v)| *v);
                            let value = format_json_value(opt, val, multi);
                            let swatch_rgb = (opt.kind == McmOptionType::Color)
                                .then(|| json_option_rgb(opt, val, multi));
                            let shade = if opt.enabled && !opt.visible_disabled { Shade::Bright } else { Shade::Dim };
                            let indent = f32::from(opt.indent) * 14.0;
                            let val_reserve = if swatch_rgb.is_some() { 116.0 } else { col_w * 0.28 };
                            let label = fit_text(|t| f.entry.font.width(t), &opt.title, (col_w - val_reserve - indent - 16.0).max(40.0));
                            root.spawn((Button, NativeMcmButton::OptionRow(i), boxed(from_middle(x, y, col_w, OPTION_ROW), selected)))
                                .with_children(|r| {
                                    sm_text(r, &f.entry, &label, 10.0 + indent, BASE, color(shade));
                                    if let Some(rgb) = swatch_rgb {
                                        let vw = f.entry.font.width(&value);
                                        spawn_inline_swatch(r, col_w - vw - 40.0, rgb);
                                    }
                                    if !value.is_empty() {
                                        let vw = f.entry.font.width(&value);
                                        sm_text(r, &f.entry, &value, col_w - vw - 10.0, BASE, color(shade));
                                    }
                                });
                        }
                    }
                }
            }
            ModSource::CodeMod { id, .. } => {
                if let Some(launch) = launch {
                    if let Some(schema) = launch.0.schema_view(id) {
                        let scroll = state
                            .option_scroll
                            .min(schema.keys.len().saturating_sub(vis_opt_rows));
                        for (vis_idx, (i, (key, setting))) in schema
                            .keys
                            .iter()
                            .enumerate()
                            .skip(scroll)
                            .take(vis_opt_rows)
                            .enumerate()
                        {
                            let y = top + vis_idx as f32 * OPTION_ROW;
                            let selected = state.focus == NativeMcmFocus::Options && i == state.selected_option;
                            if selected {
                                info_line = setting.description.clone().unwrap_or_default();
                                if setting.restart_required {
                                    if !info_line.is_empty() {
                                        info_line.push_str("  ");
                                    }
                                    info_line.push('[');
                                    info_line.push_str(tr("Restart required"));
                                    info_line.push(']');
                                }
                            }
                            let label_text = setting.label.as_deref().unwrap_or(key.as_str());
                            let raw_val = launch.0.configurable_value(id, key, setting);
                            let display_val = match (&setting.default, &setting.widget) {
                                (ConfigValue::Bool(_), _) => {
                                    tr(if raw_val == "true" { "On" } else { "Off" }).to_owned()
                                }
                                (_, Some(ConfigWidget::Keybind)) => {
                                    let parsed = raw_val
                                        .trim()
                                        .strip_prefix("0x")
                                        .or_else(|| raw_val.trim().strip_prefix("0X"))
                                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                                        .or_else(|| raw_val.trim().parse::<u32>().ok());
                                    parsed.map_or(raw_val, format_dx_key)
                                }
                                (_, Some(ConfigWidget::Slider { suffix: Some(sfx), .. })) => {
                                    format!("{raw_val}{sfx}")
                                }
                                _ => raw_val,
                            };
                            let label = fit_text(|t| f.entry.font.width(t), label_text, pane_w * 0.78);
                            root.spawn((Button, NativeMcmButton::OptionRow(i), boxed(from_middle(pane_left, y, pane_w, OPTION_ROW), selected)))
                                .with_children(|r| {
                                    sm_text(r, &f.entry, &label, 10.0, BASE, color(Shade::Bright));
                                    let vw = f.entry.font.width(&display_val);
                                    sm_text(r, &f.entry, &display_val, pane_w - vw - 10.0, BASE, color(Shade::Bright));
                                });
                        }
                    }
                }
            }
        }
    }

    // Bottom info / diagnostic status bar
    let footer_text = state.status_message.as_deref().unwrap_or(info_line.as_str());
    if !footer_text.is_empty() {
        let info_y = top + (MAX_VISIBLE_ROWS as f32 + 0.5) * OPTION_ROW;
        let clipped = fit_text(|t| f.small.font.width(t), footer_text, lb.width - 16.0);
        root.spawn(from_middle(lb.left, info_y, lb.width, 36.0)).with_children(|r| {
            sm_text(r, &f.small, &clipped, 8.0, 24.0, color(Shade::Bright));
        });
    }

    // Active modals (Scale, Color, List, Keybind, Text)
    if let Some(scale) = &state.scale_draft {
        draw_scale_modal(root, f, lb, scale);
    } else if let Some(col) = &state.color_draft {
        draw_color_modal(root, f, lb, col);
    } else if let Some(list) = &state.list_draft {
        draw_list_modal(root, f, lb, list);
    } else if let Some(text) = &state.text_draft {
        draw_text_modal(root, f, lb, text);
    } else if state.focus == NativeMcmFocus::KeybindModal {
        draw_keybind_modal(root, f, lb);
    }
}

/// Spawn clickable `[Default]`, `[Accept]`, `[Cancel]` footer buttons inside a modal [design].
fn spawn_modal_footer(
    box_root: &mut ChildSpawnerCommands,
    f: &Faces,
    width: f32,
    y: f32,
    show_default: bool,
) {
    let btn_h = 32.0;
    let cancel_w = (f.small.font.width(tr("Cancel")) + 24.0).clamp(80.0, 140.0);
    let accept_w = (f.small.font.width(tr("Accept")) + 24.0).clamp(80.0, 140.0);
    let def_w = (f.small.font.width(tr("Default")) + 24.0).clamp(80.0, 140.0);
    let mut rx = width - 18.0 - cancel_w;
    box_root
        .spawn((
            Button,
            NativeMcmButton::ModalCancel,
            boxed(
                Node {
                    position_type: PositionType::Absolute,
                    left: u(rx),
                    top: u(y),
                    width: u(cancel_w),
                    height: u(btn_h),
                    ..default()
                },
                false,
            ),
        ))
        .with_children(|r| {
            let lbl = tr("Cancel");
            let tw = f.small.font.width(lbl);
            sm_text(r, &f.small, lbl, (cancel_w - tw) / 2.0, 22.0, color(Shade::Bright));
        });
    rx -= accept_w + 10.0;
    box_root
        .spawn((
            Button,
            NativeMcmButton::ModalAccept,
            boxed(
                Node {
                    position_type: PositionType::Absolute,
                    left: u(rx),
                    top: u(y),
                    width: u(accept_w),
                    height: u(btn_h),
                    ..default()
                },
                true,
            ),
        ))
        .with_children(|r| {
            let lbl = tr("Accept");
            let tw = f.small.font.width(lbl);
            sm_text(r, &f.small, lbl, (accept_w - tw) / 2.0, 22.0, color(Shade::Bright));
        });
    if show_default {
        box_root
            .spawn((
                Button,
                NativeMcmButton::ModalDefault,
                boxed(
                    Node {
                        position_type: PositionType::Absolute,
                        left: u(18.0),
                        top: u(y),
                        width: u(def_w),
                        height: u(btn_h),
                        ..default()
                    },
                    false,
                ),
            ))
            .with_children(|r| {
                let lbl = tr("Default");
                let tw = f.small.font.width(lbl);
                sm_text(r, &f.small, lbl, (def_w - tw) / 2.0, 22.0, color(Shade::Bright));
            });
    }
}

fn draw_scale_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, scale: &ScaleDraft) {
    let hint = if scale.has_default() {
        tr("Left/Right: Adjust   Enter: Accept   R: Default   Esc: Cancel")
    } else {
        tr("Left/Right: Adjust   Enter: Accept   Esc: Cancel")
    };
    let count = usize::from(scale.scales.clamp(1, 3));
    let val_lines: Vec<String> = (0..count)
        .map(|i| {
            let dec = usize::from(scale.decimals[i]);
            let label = if scale.labels[i].is_empty() {
                tr("Value")
            } else {
                scale.labels[i].as_str()
            };
            format!(
                "{}: {:.*} {}  [{:.*} .. {:.*}]",
                label,
                dec,
                scale.values[i],
                scale.suffix,
                dec,
                scale.mins[i],
                dec,
                scale.maxs[i],
            )
        })
        .collect();
    let max_val_w = val_lines
        .iter()
        .map(|s| f.entry.font.width(s))
        .fold(0.0_f32, f32::max);
    let needed_w = (f.small.font.width(hint) + 36.0)
        .max(f.title.font.width(&scale.title) + 36.0)
        .max(max_val_w + 36.0);
    let width = 580.0_f32.max(needed_w).min(lb.width);
    let left = lb.left + (lb.width - width) / 2.0;
    let row_h = 68.0;
    let height = 164.0 + count as f32 * row_h;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    let bright = color(Shade::Bright);
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &scale.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 42.0, bright);
        let step_w = 34.0;
        let track_left = 18.0 + step_w + 10.0;
        let track_w = (width - 36.0 - 2.0 * (step_w + 10.0)).max(120.0);
        for (i, val_str) in val_lines.iter().enumerate() {
            let y = 62.0 + i as f32 * row_h;
            let active = i == scale.active_slider;
            let shade = if active { Shade::Bright } else { Shade::Dim };
            let val_clipped = fit_text(|t| f.entry.font.width(t), val_str, width - 36.0);
            sm_text(box_root, &f.entry, &val_clipped, 18.0, y + 22.0, color(shade));

            let bar_y = y + 34.0;
            let bar_h = 22.0;
            // Minus step button
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ScaleStep(i, -1),
                    boxed(
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(18.0),
                            top: u(bar_y),
                            width: u(step_w),
                            height: u(bar_h),
                            ..default()
                        },
                        false,
                    ),
                ))
                .with_children(|r| {
                    sm_text(r, &f.small, "-", 12.0, 17.0, bright);
                });

            // Graphical interactive slider track + proportional fill bar + thumb
            let span = scale.maxs[i] - scale.mins[i];
            let frac = if span.is_finite() && span > 0.0 {
                ((scale.values[i] - scale.mins[i]) / span).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let fill_color = if active { bright } else { color(Shade::Dim) };
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ScaleTrack(i),
                    RelativeCursorPosition::default(),
                    Node {
                        position_type: PositionType::Absolute,
                        left: u(track_left),
                        top: u(bar_y),
                        width: u(track_w),
                        height: u(bar_h),
                        border: UiRect::all(u(1.0)),
                        ..default()
                    },
                    BackgroundColor(fill_color.with_alpha(0.20)),
                    BorderColor::all(if active { border } else { fill_color.with_alpha(0.5) }),
                ))
                .with_children(|tr_node| {
                    let fill_w = (track_w * frac).max(0.0);
                    if fill_w > 0.5 {
                        tr_node.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: u(0.0),
                                top: u(0.0),
                                width: u(fill_w),
                                height: u(bar_h - 2.0),
                                ..default()
                            },
                            BackgroundColor(fill_color),
                            Pickable::IGNORE,
                        ));
                    }
                    let thumb_x = (track_w * frac - 3.0).clamp(0.0, (track_w - 6.0).max(0.0));
                    tr_node.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(thumb_x),
                            top: u(-2.0),
                            width: u(6.0),
                            height: u(bar_h + 2.0),
                            ..default()
                        },
                        BackgroundColor(Color::WHITE),
                        Pickable::IGNORE,
                    ));
                });

            // Plus step button
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ScaleStep(i, 1),
                    boxed(
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(track_left + track_w + 10.0),
                            top: u(bar_y),
                            width: u(step_w),
                            height: u(bar_h),
                            ..default()
                        },
                        false,
                    ),
                ))
                .with_children(|r| {
                    sm_text(r, &f.small, "+", 11.0, 17.0, bright);
                });
        }
        spawn_modal_footer(box_root, f, width, height - 74.0, scale.has_default());
        let hint_clipped = fit_text(|t| f.small.font.width(t), hint, width - 36.0);
        sm_text(box_root, &f.small, &hint_clipped, 18.0, height - 18.0, color(Shade::Dim));
    });
}

fn draw_color_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, col: &ColorDraft) {
    let hint = if col.has_default() {
        tr("Left/Right: Adjust   Enter: Accept   R: Default   Esc: Cancel")
    } else {
        tr("Left/Right: Adjust   Enter: Accept   Esc: Cancel")
    };
    let width = 600.0_f32.min(lb.width);
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 430.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    let bright = color(Shade::Bright);

    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &col.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 40.0, bright);

        // Live color preview swatch + Hex & RGB readout
        box_root.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: u(18.0),
                top: u(56.0),
                width: u(96.0),
                height: u(48.0),
                border: UiRect::all(u(LINE)),
                ..default()
            },
            BackgroundColor(Color::srgb_u8(col.rgb[0], col.rgb[1], col.rgb[2])),
            BorderColor::all(border),
            Pickable::IGNORE,
        ));
        let readout = format!(
            "{}   R:{}  G:{}  B:{}",
            col.hex(),
            col.rgb[0],
            col.rgb[1],
            col.rgb[2]
        );
        sm_text(box_root, &f.entry, &readout, 128.0, 88.0, bright);

        // 12 clickable preset swatches
        let swatch_w = ((width - 36.0 - 11.0 * 6.0) / 12.0).max(24.0);
        for (idx, &(_, rgb)) in COLOR_PRESETS.iter().enumerate() {
            let sx = 18.0 + idx as f32 * (swatch_w + 6.0);
            let is_match = col.rgb == rgb;
            box_root.spawn((
                Button,
                NativeMcmButton::ColorPreset(idx),
                Node {
                    position_type: PositionType::Absolute,
                    left: u(sx),
                    top: u(116.0),
                    width: u(swatch_w),
                    height: u(26.0),
                    border: UiRect::all(u(if is_match { 2.0 } else { 1.0 })),
                    ..default()
                },
                BackgroundColor(Color::srgb_u8(rgb[0], rgb[1], rgb[2])),
                BorderColor::all(if is_match { Color::WHITE } else { border }),
            ));
        }

        // 3 interactive R / G / B visual slider bars
        let channels = [
            (tr("Red"), Color::srgb_u8(235, 64, 64)),
            (tr("Green"), Color::srgb_u8(64, 220, 96)),
            (tr("Blue"), Color::srgb_u8(72, 160, 255)),
        ];
        let step_w = 34.0;
        let track_left = 18.0 + step_w + 10.0;
        let track_w = (width - 36.0 - 2.0 * (step_w + 10.0)).max(120.0);
        for (ch, (ch_label, ch_color)) in channels.into_iter().enumerate() {
            let y = 156.0 + ch as f32 * 64.0;
            let active = ch == col.active_channel;
            let shade = if active { Shade::Bright } else { Shade::Dim };
            let line = format!("{ch_label}: {}  [0 .. 255]", col.rgb[ch]);
            sm_text(box_root, &f.entry, &line, 18.0, y + 20.0, color(shade));

            let bar_y = y + 30.0;
            let bar_h = 22.0;
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ColorStep(ch, -1),
                    boxed(
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(18.0),
                            top: u(bar_y),
                            width: u(step_w),
                            height: u(bar_h),
                            ..default()
                        },
                        false,
                    ),
                ))
                .with_children(|r| {
                    sm_text(r, &f.small, "-", 12.0, 17.0, bright);
                });

            let frac = f32::from(col.rgb[ch]) / 255.0;
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ColorTrack(ch),
                    RelativeCursorPosition::default(),
                    Node {
                        position_type: PositionType::Absolute,
                        left: u(track_left),
                        top: u(bar_y),
                        width: u(track_w),
                        height: u(bar_h),
                        border: UiRect::all(u(1.0)),
                        ..default()
                    },
                    BackgroundColor(ch_color.with_alpha(0.22)),
                    BorderColor::all(if active { border } else { ch_color.with_alpha(0.55) }),
                ))
                .with_children(|tr_node| {
                    let fill_w = (track_w * frac).max(0.0);
                    if fill_w > 0.5 {
                        tr_node.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: u(0.0),
                                top: u(0.0),
                                width: u(fill_w),
                                height: u(bar_h - 2.0),
                                ..default()
                            },
                            BackgroundColor(ch_color),
                            Pickable::IGNORE,
                        ));
                    }
                    let thumb_x = (track_w * frac - 3.0).clamp(0.0, (track_w - 6.0).max(0.0));
                    tr_node.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(thumb_x),
                            top: u(-2.0),
                            width: u(6.0),
                            height: u(bar_h + 2.0),
                            ..default()
                        },
                        BackgroundColor(Color::WHITE),
                        Pickable::IGNORE,
                    ));
                });

            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ColorStep(ch, 1),
                    boxed(
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(track_left + track_w + 10.0),
                            top: u(bar_y),
                            width: u(step_w),
                            height: u(bar_h),
                            ..default()
                        },
                        false,
                    ),
                ))
                .with_children(|r| {
                    sm_text(r, &f.small, "+", 11.0, 17.0, bright);
                });
        }

        spawn_modal_footer(box_root, f, width, height - 74.0, col.has_default());
        let hint_clipped = fit_text(|t| f.small.font.width(t), hint, width - 36.0);
        sm_text(box_root, &f.small, &hint_clipped, 18.0, height - 18.0, color(Shade::Dim));
    });
}

fn draw_list_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, list: &ListDraft) {
    let width = lb.width.min(480.0);
    let left = lb.left + (lb.width - width) / 2.0;
    let shown = list.items.len().clamp(1, MAX_LIST_ROWS);
    let height = 96.0 + shown as f32 * OPTION_ROW;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    let scroll = list.scroll.min(list.items.len().saturating_sub(MAX_LIST_ROWS));
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &list.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 40.0, color(Shade::Bright));
        for (vis_idx, (i, (_, text, enabled))) in list
            .items
            .iter()
            .enumerate()
            .skip(scroll)
            .take(MAX_LIST_ROWS)
            .enumerate()
        {
            let y = 56.0 + vis_idx as f32 * OPTION_ROW;
            let shade = if *enabled { Shade::Bright } else { Shade::Dim };
            box_root
                .spawn((
                    Button,
                    NativeMcmButton::ListPick(i),
                    boxed(
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(14.0),
                            top: u(y),
                            width: u(width - 28.0),
                            height: u(OPTION_ROW),
                            ..default()
                        },
                        i == list.cursor,
                    ),
                ))
                .with_children(|r| {
                    let fitted = fit_text(|t| f.entry.font.width(t), text, (width - 48.0).max(1.0));
                    sm_text(r, &f.entry, &fitted, 10.0, BASE, color(shade));
                });
        }
    });
}

fn draw_text_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox, draft: &TextDraft) {
    let width = lb.width.min(540.0);
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 180.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), &draft.title, width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 18.0, 42.0, color(Shade::Bright));
        let shown = format!("{}|", draft.value);
        let clipped = fit_text(|t| f.entry.font.width(t), &shown, width - 36.0);
        sm_text(box_root, &f.entry, &clipped, 18.0, 104.0, color(Shade::Bright));
        let hint = fit_text(|t| f.small.font.width(t), tr("Enter: Save   Esc: Cancel"), width - 36.0);
        sm_text(
            box_root,
            &f.small,
            &hint,
            18.0,
            height - 20.0,
            color(Shade::Dim),
        );
    });
}

fn draw_keybind_modal(root: &mut ChildSpawnerCommands, f: &Faces, lb: ListBox) {
    let width = 420.0;
    let left = lb.left + (lb.width - width) / 2.0;
    let height = 140.0;
    let top = (page_h() - height) / 2.0;
    let (border, _) = highlight_colors();
    root.spawn((
        Node {
            border: UiRect::all(u(LINE)),
            ..from_middle(left, top, width, height)
        },
        BackgroundColor(Color::BLACK),
        BorderColor::all(border),
        bevy::ui::FocusPolicy::Block,
        GlobalZIndex(114),
    ))
    .with_children(|box_root| {
        let title_clipped = fit_text(|t| f.title.font.width(t), tr("Press a control..."), width - 36.0);
        let hint_clipped = fit_text(|t| f.small.font.width(t), tr("Esc: Cancel"), width - 36.0);
        sm_text(box_root, &f.title, &title_clipped, 24.0, 62.0, color(Shade::Bright));
        sm_text(box_root, &f.small, &hint_clipped, 24.0, 108.0, color(Shade::Dim));
    });
}

fn mod_log_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("NVF_PLAY_TEST_MOD_LOG").is_some())
}

fn active_mod_log_summary(state: &NativeMcmState) -> Option<String> {
    match state.mods.get(state.selected_mod)? {
        ModSource::LegacyMcm { name, .. } => {
            let mut parts = Vec::new();
            for opt in state.legacy_snapshot.options.iter().take(6) {
                parts.push(format!("{} {:?}={}", opt.id, opt.title, opt.value_num));
            }
            Some(format!("native mcm: mod {name:?} [Legacy] options: {}", parts.join(", ")))
        }
        ModSource::McmJson { json_index, name } => {
            let jm = state.json_mods.get(*json_index)?;
            let (_, sm) = active_json_submenu(jm, state.selected_submenu)?;
            let mut parts = Vec::new();
            for (i, opt) in sm.options.iter().enumerate().take(6) {
                let val = state
                    .active_json_values
                    .iter()
                    .find_map(|(idx, v)| (*idx == i).then_some(*v))
                    .unwrap_or(0.0);
                parts.push(format!("{} {:?}={}", opt.id, opt.title, val));
            }
            Some(format!("native mcm: mod {name:?} [JSON] options: {}", parts.join(", ")))
        }
        ModSource::CodeMod { .. } => None,
    }
}

/// Borrow `rt.game` against the real played `SimState::world` (via [`crate::script::with_world`])
/// whenever `SimState` is present so live JSON globals, dynamic `numVar` instances, and
/// world-dependent callbacks operate on the played world rather than the stand-in world [design].
fn with_live_game<R>(
    script: Option<&mut crate::script::ScriptState>,
    sim: Option<&mut crate::sim::SimState>,
    f: impl FnOnce(Option<&mut fnv_game::Game<'_>>) -> R,
) -> R {
    match (script.and_then(|s| s.rt.as_mut()), sim) {
        (Some(rt), Some(sim)) => crate::script::with_world(rt, sim, |rt| f(Some(&mut rt.game))),
        (Some(rt), None) => f(Some(&mut rt.game)),
        (None, _) => f(None),
    }
}

/// Synchronize `NativeMcmState` and `ModsEntry` when opt-in Native MCM is enabled.
///
/// Design guarantees:
/// - **Single driver lifecycle owner:** `tiles::mods::tick` / `tiles::mods::close` own
///   `McmDriver::open` / `McmDriver::close` and `page_menu_event`; this system never opens
///   or closes `McmDriver`.
/// - **Single `ModsEntry` owner:** when `cfg.enabled` is true, this system (ordered after
///   `crate::tiles::write`) is the sole writer of `ModsEntry`, setting it `true` or `false`
///   from lightweight availability (Legacy MCM + JSON + Code Mods + `LegacyModsAvailable`).
/// - **Deferred discovery & session reset:** `json_loaded` is never latched while `script.rt`
///   is `None`; runtime replacement or save-load resets discovery, scroll, selection, caches,
///   and modal drafts.
/// - **Zero off-page snapshot / per-frame INI disk churn:** full `McmDriver::snapshot` and
///   cached JSON reads run only while `Page::Mods` is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync_native_mcm(
    cfg: Res<NativeMcmConfig>,
    paused: Res<Paused>,
    page: Res<Page>,
    mut state: ResMut<NativeMcmState>,
    mut mods_entry: ResMut<ModsEntry>,
    legacy_avail: Option<Res<LegacyModsAvailable>>,
    launch: Option<Res<Launch>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
) {
    if !cfg.enabled {
        return;
    }

    // 1. Detect runtime replacement, save-load, or teardown -> full state reset.
    let current_session = script
        .as_deref()
        .and_then(|s| s.rt.as_ref())
        .map(|rt| (rt.runtime_id, rt.session_epoch));
    if current_session != state.last_session {
        state.reset_for_session_change();
        state.last_session = current_session;
    }

    // 2. Discover Data/MCM/*.json ONLY once a live ScriptState runtime exists so
    //    requirements_met(...) always evaluates against the real Game & load order.
    if !state.json_loaded {
        with_live_game(script.as_deref_mut(), sim.as_deref_mut(), |game| {
            if let Some(g) = game {
                state.json_loaded = true;
                let dir = cfg.resolved_data_dir();
                let mut discovered = mcm_json::discover_mcm_json_mods_from_vfs();
                if discovered.is_empty() {
                    if let Some(d) = dir.as_deref() {
                        discovered = mcm_json::discover_mcm_json_mods(d);
                    }
                }
                state.json_mods = discovered
                    .into_iter()
                    .filter(|m| mcm_json::requirements_met(g, dir.as_deref(), &m.requirements))
                    .collect();
                if !state.json_mods.is_empty() {
                    info!("native mcm: discovered {} Data/MCM/*.json mod(s)", state.json_mods.len());
                }
            }
        });
    }

    let on_mods = paused.0 && *page == Page::Mods;
    let just_opened = on_mods && !state.was_open;
    let just_closed = !on_mods && state.was_open;
    state.was_open = on_mods;

    if just_closed {
        state.clear_transient_page_state();
    }

    // 3. Off-page fast path: lightweight availability only (no driver snapshot, no INI reads).
    if !on_mods {
        let has_legacy = script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| fnv_game::mcm_shim::has_registered_legacy_mods(&rt.game));
        let has_codemods = launch
            .as_deref()
            .is_some_and(|l| !configurable_codemods(l).is_empty());
        let has_legacy_tiles = legacy_avail.as_deref().is_some_and(|a| a.0);
        mods_entry.0 = has_legacy || !state.json_mods.is_empty() || has_codemods || has_legacy_tiles;
        return;
    }

    // 4. Active Page::Mods path: borrow the played world once for driver snapshot, JSON refresh,
    //    and legacy modal synchronization.
    with_live_game(script.as_deref_mut(), sim.as_deref_mut(), |mut game| {
        if let Some(g) = game.as_deref() {
            state.legacy_snapshot = McmDriver::snapshot(g);
        }
        state.rebuild_mod_list(launch.as_deref());
        state.clamp_option_cursor(launch.as_deref());

        if just_opened {
            if let Some(ModSource::LegacyMcm { mod_index, mod_index2, .. }) = state.mods.get(state.selected_mod) {
                if let Some(g) = game.as_deref_mut() {
                    McmDriver::select_mod_menu(g, *mod_index, *mod_index2, 0);
                }
            }
            info!(
                "native mcm: opened ({} total mods: {} legacy, {} json, {} codemods): {}",
                state.mods.len(),
                state.legacy_snapshot.mods.len(),
                state.json_mods.len(),
                launch.as_deref().map_or(0, |l| configurable_codemods(l).len()),
                state.mods.iter().map(ModSource::display_name).collect::<Vec<_>>().join(", "),
            );
        }

        // Refresh cached JSON option values for the currently selected submenu (zero per-frame INI reopens).
        state.active_json_values.clear();
        state.active_json_multi.clear();
        if let Some(ModSource::McmJson { json_index, .. }) = state.mods.get(state.selected_mod).cloned() {
            if let (Some(jm), Some(g)) = (state.json_mods.get(json_index).cloned(), game.as_deref()) {
                let config_dir = state.config_dir(&cfg);
                let fallback_config_dir = state.fallback_config_dir(&cfg);
                if let Some((_, sm)) = active_json_submenu(&jm, state.selected_submenu) {
                    for (i, opt) in sm.options.iter().enumerate() {
                        let v = mcm_json::read_option_value_cached_with_fallback(
                            g,
                            jm.save_file.as_deref(),
                            opt,
                            config_dir.as_deref(),
                            fallback_config_dir.as_deref(),
                            &mut state.ini_cache,
                        );
                        state.active_json_values.push((i, v));
                        if matches!(opt.kind, McmOptionType::MultiScale | McmOptionType::Color) {
                            let mv = mcm_json::read_option_values_cached_with_fallback(
                                g,
                                jm.save_file.as_deref(),
                                opt,
                                config_dir.as_deref(),
                                fallback_config_dir.as_deref(),
                                &mut state.ini_cache,
                            );
                            state.active_json_multi.push((i, mv));
                        }
                    }
                }
            }
        }

        // Under `NVF_PLAY_TEST_MOD_LOG=1`, log the active mod's visible option values whenever
        // they change so live smoke runs can assert before/after/reloaded values [design].
        if mod_log_enabled() {
            if let Some(summary) = active_mod_log_summary(&state) {
                if summary != state.last_mod_log {
                    info!("{summary}");
                    state.last_mod_log = summary;
                }
            }
        }

        // Sync legacy modals opened by a mod script (MCM_RGB / _ShowScale == 2 / _ShowList == 2).
        // Deadlines advance independently of snapshot presence so a script that hides its modal
        // while processing `_DefaultScale` cannot leave a native draft stuck forever [design].
        let st = &mut *state;
        let mut clear_default_req = false;
        let mut close_legacy_color = false;
        if let Some(draft) = st.color_draft.as_mut() {
            if draft.json_target.is_none() {
                match &st.legacy_snapshot.color_modal {
                    Some(cm) if cm.option_id == draft.option_id => {
                        if draft.awaiting_default {
                            if !st.legacy_snapshot.default_scale_pending {
                                draft.rgb = cm.rgb;
                                draft.awaiting_default = false;
                                draft.default_wait_frames = 0;
                            } else {
                                draft.default_wait_frames = draft.default_wait_frames.saturating_add(1);
                                if draft.default_wait_frames >= LEGACY_DEFAULT_WAIT_MAX_FRAMES {
                                    draft.rgb = draft.initial_rgb;
                                    draft.awaiting_default = false;
                                    draft.default_wait_frames = 0;
                                    clear_default_req = true;
                                }
                            }
                        } else if draft.awaiting_init && !draft.user_edited {
                            draft.rgb = cm.rgb;
                            draft.initial_rgb = cm.rgb;
                            if !cm.initializing {
                                draft.awaiting_init = false;
                                draft.init_wait_frames = 0;
                            } else {
                                // Unlock `can_accept()` after LEGACY_COLOR_INIT_WAIT_MAX_FRAMES
                                // while keeping `awaiting_init = true` so a slower script reply
                                // still reconciles an untouched draft [design].
                                draft.init_wait_frames = draft
                                    .init_wait_frames
                                    .saturating_add(1)
                                    .min(LEGACY_COLOR_INIT_WAIT_MAX_FRAMES);
                            }
                        }
                    }
                    _ => {
                        if draft.awaiting_default {
                            draft.default_wait_frames = draft.default_wait_frames.saturating_add(1);
                            if !st.legacy_snapshot.default_scale_pending
                                || draft.default_wait_frames >= LEGACY_DEFAULT_WAIT_MAX_FRAMES
                            {
                                clear_default_req = true;
                                close_legacy_color = true;
                            }
                        } else {
                            close_legacy_color = true;
                        }
                    }
                }
            }
        }
        if close_legacy_color {
            st.color_draft = None;
            st.dragging_slider = None;
            if st.focus == NativeMcmFocus::ColorModal {
                st.focus = NativeMcmFocus::Options;
            }
        }
        if st.color_draft.is_none() {
            if let Some(cm) = &st.legacy_snapshot.color_modal {
                st.color_draft = Some(ColorDraft {
                    option_id: cm.option_id,
                    title: cm.title.clone(),
                    rgb: cm.rgb,
                    initial_rgb: cm.rgb,
                    active_channel: 0,
                    default_rgb: None,
                    json_target: None,
                    awaiting_init: cm.initializing,
                    init_wait_frames: 0,
                    user_edited: false,
                    awaiting_default: false,
                    default_wait_frames: 0,
                    dirty_channels: [false; 3],
                });
                st.focus = NativeMcmFocus::ColorModal;
            }
        }

        let mut close_legacy_scale = false;
        if let Some(draft) = st.scale_draft.as_mut() {
            if draft.json_target.is_none() && draft.codemod_target.is_none() {
                match &st.legacy_snapshot.scale_modal {
                    Some(sm) if sm.option_id == draft.option_id => {
                        if draft.awaiting_default {
                            if !st.legacy_snapshot.default_scale_pending {
                                draft.values = sm.values;
                                draft.awaiting_default = false;
                                draft.default_wait_frames = 0;
                            } else {
                                draft.default_wait_frames = draft.default_wait_frames.saturating_add(1);
                                if draft.default_wait_frames >= LEGACY_DEFAULT_WAIT_MAX_FRAMES {
                                    draft.awaiting_default = false;
                                    draft.default_wait_frames = 0;
                                    clear_default_req = true;
                                }
                            }
                        }
                    }
                    _ => {
                        if draft.awaiting_default {
                            draft.default_wait_frames = draft.default_wait_frames.saturating_add(1);
                            if !st.legacy_snapshot.default_scale_pending
                                || draft.default_wait_frames >= LEGACY_DEFAULT_WAIT_MAX_FRAMES
                            {
                                clear_default_req = true;
                                close_legacy_scale = true;
                            }
                        } else {
                            close_legacy_scale = true;
                        }
                    }
                }
            }
        }
        if close_legacy_scale {
            st.scale_draft = None;
            st.dragging_slider = None;
            if st.focus == NativeMcmFocus::ScaleModal {
                st.focus = NativeMcmFocus::Options;
            }
        }
        if st.scale_draft.is_none() {
            if let Some(sm) = &st.legacy_snapshot.scale_modal {
                st.scale_draft = Some(ScaleDraft {
                    option_id: sm.option_id,
                    title: sm.title.clone(),
                    multi: sm.multi,
                    scales: sm.scales,
                    active_slider: 0,
                    labels: sm.labels.clone(),
                    values: sm.values,
                    mins: sm.mins,
                    maxs: sm.maxs,
                    increments: sm.increments,
                    decimals: sm.decimals,
                    suffix: sm.suffix.clone(),
                    json_target: None,
                    codemod_target: None,
                    default_value: None,
                    default_values: None,
                    awaiting_default: false,
                    default_wait_frames: 0,
                    dirty_channels: [false; 3],
                });
                st.focus = NativeMcmFocus::ScaleModal;
            }
        }
        if clear_default_req {
            if let Some(g) = game {
                McmDriver::clear_default_scale(g);
            }
        }
    });
    if let Some(lm) = &state.legacy_snapshot.list_modal {
        if state.list_draft.is_none() {
            let cursor = usize::from(lm.selected.saturating_sub(1)).min(lm.items.len().saturating_sub(1));
            let mut scroll = 0;
            adjust_scroll(&mut scroll, cursor, lm.items.len(), MAX_LIST_ROWS);
            state.list_draft = Some(ListDraft {
                title: lm.title.clone(),
                items: lm.items.clone(),
                cursor,
                scroll,
                json_target: None,
                codemod_target: None,
            });
            state.focus = NativeMcmFocus::ListModal;
        }
    }
    if state.legacy_snapshot.awaiting_keybind.is_some() {
        state.focus = NativeMcmFocus::KeybindModal;
    }

    let has_legacy_tiles = legacy_avail.as_deref().is_some_and(|a| a.0);
    mods_entry.0 = !state.mods.is_empty() || has_legacy_tiles;
}

/// Handle keyboard and button input while `Page::Mods` is open in Native MCM mode.
/// Returns `true` if the user pressed Esc/Backspace at the top level to leave `Page::Mods`.
pub(super) fn handle_input(
    cfg: &NativeMcmConfig,
    keys: &ButtonInput<KeyCode>,
    typed: &[SearchKey],
    state: &mut NativeMcmState,
    launch: Option<&Launch>,
    mut game: Option<&mut fnv_game::Game<'_>>,
    commands: &mut Commands,
) -> bool {
    let fast_step = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    // 1. Keybind capture modal (Legacy MCM, JSON Extender, or WASM Code Mod)
    if state.focus == NativeMcmFocus::KeybindModal {
        if keys.just_pressed(KeyCode::Escape) {
            cancel_active_modal(state, game.as_deref_mut());
            return false;
        }
        for &k in keys.get_just_pressed() {
            if let Some(dx) = keycode_to_dx_scancode(k) {
                commit_keybind_scancode(cfg, state, dx, game.as_deref_mut(), commands);
                return false;
            }
        }
        return false;
    }

    // 2. Text / unbounded numeric modal (WASM Code Mods)
    if state.focus == NativeMcmFocus::TextModal {
        if keys.just_pressed(KeyCode::Escape) || typed.contains(&SearchKey::Escape) {
            cancel_active_modal(state, game.as_deref_mut());
            return false;
        }
        if let Some(draft) = state.text_draft.as_mut() {
            for k in typed {
                match k {
                    SearchKey::Text(t) if draft.value.len() + t.len() <= 4096 => {
                        draft.value.push_str(t);
                    }
                    SearchKey::Backspace => {
                        draft.value.pop();
                    }
                    _ => {}
                }
            }
            if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter])
                || typed.contains(&SearchKey::Enter)
            {
                let committed = state.text_draft.take().unwrap();
                codemod_settings::queue_config(commands, committed.id, committed.key, committed.value);
                state.focus = NativeMcmFocus::Options;
            }
        }
        return false;
    }

    // 2b. Live mod search box
    if state.focus == NativeMcmFocus::Search {
        if keys.just_pressed(KeyCode::Escape) || typed.contains(&SearchKey::Escape) {
            if !state.search.is_empty() {
                state.search.clear();
                state.mod_scroll = 0;
            }
            state.focus = NativeMcmFocus::ModRail;
            return false;
        }
        if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::ArrowDown])
            || typed.contains(&SearchKey::Enter)
        {
            let vis = state.filtered_mod_indices();
            if let Some(&first) = vis.first() {
                if !vis.contains(&state.selected_mod) {
                    select_mod_at(state, first, game.as_deref_mut());
                }
            }
            state.focus = NativeMcmFocus::ModRail;
            return false;
        }
        for k in typed {
            match k {
                SearchKey::Text(t) if state.search.len() + t.len() <= 128 => {
                    state.search.push_str(t);
                    state.mod_scroll = 0;
                }
                SearchKey::Backspace => {
                    state.search.pop();
                    state.mod_scroll = 0;
                }
                _ => {}
            }
        }
        let vis = state.filtered_mod_indices();
        if let Some(&first) = vis.first() {
            if !vis.contains(&state.selected_mod) {
                select_mod_at(state, first, game.as_deref_mut());
            }
        }
        return false;
    }

    // 3. Visual RGB Color Picker modal (Legacy MCM `_type == 9` or JSON Extender `type: 9`)
    if state.focus == NativeMcmFocus::ColorModal {
        if keys.just_pressed(KeyCode::Escape) {
            cancel_active_modal(state, game.as_deref_mut());
            return false;
        }
        if let Some(draft) = state.color_draft.as_mut() {
            let delta = if fast_step { 10 } else { 1 };
            let was_waiting_def = draft.awaiting_default && draft.json_target.is_none();
            if keys.any_just_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
                draft.step(-delta);
                if was_waiting_def {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::clear_default_scale(g);
                    }
                }
            } else if keys.any_just_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) {
                draft.step(delta);
                if was_waiting_def {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::clear_default_scale(g);
                    }
                }
            } else if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                draft.active_channel = draft.active_channel.saturating_sub(1);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
                draft.active_channel = (draft.active_channel + 1).min(2);
            } else if keys.just_pressed(KeyCode::KeyR) {
                if draft.json_target.is_none() {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::default_scale(g);
                        draft.awaiting_default = true;
                        draft.default_wait_frames = 0;
                    }
                } else {
                    draft.reset_to_default();
                }
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                if !draft.can_accept() {
                    return false;
                }
                let committed = state.color_draft.take().unwrap();
                commit_color_draft(cfg, state, committed, game.as_deref_mut());
            }
        }
        return false;
    }

    // 3b. Scale / multi-scale modal (Legacy MCM, JSON Extender, or WASM Code Mod)
    if state.focus == NativeMcmFocus::ScaleModal {
        if keys.just_pressed(KeyCode::Escape) {
            cancel_active_modal(state, game.as_deref_mut());
            return false;
        }
        if let Some(draft) = state.scale_draft.as_mut() {
            let mult = if fast_step { 10.0 } else { 1.0 };
            let was_waiting_def =
                draft.awaiting_default && draft.json_target.is_none() && draft.codemod_target.is_none();
            if keys.any_just_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
                draft.awaiting_default = false;
                draft.default_wait_frames = 0;
                draft.step(-mult);
                if was_waiting_def {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::clear_default_scale(g);
                    }
                }
            } else if keys.any_just_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) {
                draft.awaiting_default = false;
                draft.default_wait_frames = 0;
                draft.step(mult);
                if was_waiting_def {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::clear_default_scale(g);
                    }
                }
            } else if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) && draft.scales > 1 {
                draft.active_slider = draft.active_slider.saturating_sub(1);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) && draft.scales > 1 {
                draft.active_slider = (draft.active_slider + 1).min(usize::from(draft.scales - 1));
            } else if keys.just_pressed(KeyCode::KeyR) {
                if draft.json_target.is_none() && draft.codemod_target.is_none() {
                    if let Some(g) = game.as_deref_mut() {
                        McmDriver::default_scale(g);
                        draft.awaiting_default = true;
                        draft.default_wait_frames = 0;
                    }
                } else {
                    draft.reset_to_default();
                }
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                // Wait for a pending legacy MCM _DefaultScale reply rather than committing a stale value.
                if draft.awaiting_default {
                    return false;
                }
                let committed = state.scale_draft.take().unwrap();
                commit_scale_draft(cfg, state, committed, game.as_deref_mut(), commands);
            }
        }
        return false;
    }

    // 4. Choice list modal (Legacy MCM, JSON Extender, or WASM Code Mod)
    if state.focus == NativeMcmFocus::ListModal {
        if keys.just_pressed(KeyCode::Escape) {
            cancel_active_modal(state, game.as_deref_mut());
            return false;
        }
        if let Some(draft) = state.list_draft.as_mut() {
            if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                draft.cursor = draft.cursor.saturating_sub(1);
                adjust_scroll(&mut draft.scroll, draft.cursor, draft.items.len(), MAX_LIST_ROWS);
            } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) && !draft.items.is_empty() {
                draft.cursor = (draft.cursor + 1).min(draft.items.len() - 1);
                adjust_scroll(&mut draft.scroll, draft.cursor, draft.items.len(), MAX_LIST_ROWS);
            } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                let committed = state.list_draft.take().unwrap();
                commit_list_draft(cfg, state, committed, game.as_deref_mut(), commands);
            }
        }
        return false;
    }

    // 5. Top-level Esc/Backspace leaves Page::Mods (or backs out from Options -> ModRail)
    if keys.any_just_pressed([KeyCode::Escape, KeyCode::Backspace]) {
        if state.focus == NativeMcmFocus::Options {
            state.focus = NativeMcmFocus::ModRail;
            return false;
        }
        return true;
    }

    // 5b. Press `/` to jump straight into mod list search
    if keys.just_pressed(KeyCode::Slash) {
        state.focus = NativeMcmFocus::Search;
        return false;
    }

    // 6. Switch between ModRail and Options
    if keys.just_pressed(KeyCode::Tab) {
        state.focus = match state.focus {
            NativeMcmFocus::ModRail => NativeMcmFocus::Options,
            _ => NativeMcmFocus::ModRail,
        };
        return false;
    }

    match state.focus {
        NativeMcmFocus::ModRail => {
            let visible = state.filtered_mod_indices();
            if !visible.is_empty() {
                let cur_pos = visible.iter().position(|&i| i == state.selected_mod).unwrap_or(0);
                let mut next_pos = cur_pos;
                if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                    next_pos = next_pos.saturating_sub(1);
                } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
                    next_pos = (next_pos + 1).min(visible.len() - 1);
                }
                let next_mod = visible[next_pos];
                if next_mod != state.selected_mod {
                    select_mod_at(state, next_mod, game.as_deref_mut());
                }
                if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::ArrowRight, KeyCode::KeyD]) {
                    if let Some(ModSource::LegacyMcm { mod_index, mod_index2, .. }) = state.mods.get(state.selected_mod) {
                        if let Some(g) = game.as_deref_mut() {
                            McmDriver::select_mod_menu(g, *mod_index, *mod_index2, 0);
                        }
                    }
                    state.focus = NativeMcmFocus::Options;
                }
            }
        }
        NativeMcmFocus::Options => {
            let cols = state.active_columns();
            let count = state.active_option_count(launch);
            let active = state.mods.get(state.selected_mod).cloned();
            let is_legacy = matches!(&active, Some(ModSource::LegacyMcm { .. }));
            if keys.any_just_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
                if cols == 2 && is_legacy {
                    if let Some(cur) = state.legacy_snapshot.options.get(state.selected_option) {
                        let slot = usize::from(cur.id.saturating_sub(1));
                        if slot % 2 == 1 {
                            let row = slot / 2;
                            if let Some(left_idx) = state
                                .legacy_snapshot
                                .options
                                .iter()
                                .position(|o| usize::from(o.id.saturating_sub(1)) == row * 2)
                            {
                                state.selected_option = left_idx;
                                state.clamp_option_cursor(launch);
                                if let Some(g) = game.as_deref_mut() {
                                    McmDriver::hover_option(g, legacy_hover_id(state, state.selected_option));
                                }
                                return false;
                            }
                        }
                    }
                    state.focus = NativeMcmFocus::ModRail;
                } else if cols == 2 && state.selected_option % 2 == 1 {
                    state.selected_option = state.selected_option.saturating_sub(1);
                    state.clamp_option_cursor(launch);
                } else {
                    state.focus = NativeMcmFocus::ModRail;
                }
                return false;
            }
            if cols == 2 && keys.any_just_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) {
                if is_legacy {
                    if let Some(cur) = state.legacy_snapshot.options.get(state.selected_option) {
                        let slot = usize::from(cur.id.saturating_sub(1));
                        if slot % 2 == 0 {
                            let row = slot / 2;
                            if let Some(right_idx) = state
                                .legacy_snapshot
                                .options
                                .iter()
                                .position(|o| usize::from(o.id.saturating_sub(1)) == row * 2 + 1)
                            {
                                state.selected_option = right_idx;
                                state.clamp_option_cursor(launch);
                                if let Some(g) = game.as_deref_mut() {
                                    McmDriver::hover_option(g, legacy_hover_id(state, state.selected_option));
                                }
                            }
                        }
                    }
                } else if state.selected_option % 2 == 0 && state.selected_option + 1 < count {
                    state.selected_option += 1;
                    state.clamp_option_cursor(launch);
                }
                return false;
            }
            if keys.just_pressed(KeyCode::KeyR) {
                reset_active_defaults(cfg, state, launch, game.as_deref_mut(), commands);
                return false;
            }
            // Submenu switching via PageUp/PageDown or [ / ]
            let tab_count = match &active {
                Some(ModSource::LegacyMcm { .. }) => legacy_submenu_tabs(state).len(),
                Some(ModSource::McmJson { json_index, .. }) => state
                    .json_mods
                    .get(*json_index)
                    .map_or(0, |jm| editable_json_submenus(jm).len()),
                _ => 0,
            };
            if tab_count > 1 {
                if keys.any_just_pressed([KeyCode::PageUp, KeyCode::BracketLeft]) {
                    let prev_tab = state.selected_submenu.saturating_sub(1);
                    select_submenu_at(state, prev_tab, game.as_deref_mut());
                } else if keys.any_just_pressed([KeyCode::PageDown, KeyCode::BracketRight]) {
                    let next_tab = (state.selected_submenu + 1).min(tab_count - 1);
                    select_submenu_at(state, next_tab, game.as_deref_mut());
                }
            }

            if count > 0 {
                let prev_selected = state.selected_option;
                let moved_by_key = keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW, KeyCode::ArrowDown, KeyCode::KeyS]);
                if cols == 2 && is_legacy {
                    let cur_col = state
                        .legacy_snapshot
                        .options
                        .get(state.selected_option)
                        .map_or(0, |o| usize::from(o.id.saturating_sub(1)) % 2);
                    if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                        let prev = (0..state.selected_option)
                            .rev()
                            .find(|&idx| {
                                usize::from(state.legacy_snapshot.options[idx].id.saturating_sub(1)) % 2
                                    == cur_col
                            })
                            .or_else(|| state.selected_option.checked_sub(1));
                        if let Some(p) = prev {
                            state.selected_option = p;
                        }
                    } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
                        let next = ((state.selected_option + 1)..count)
                            .find(|&idx| {
                                usize::from(state.legacy_snapshot.options[idx].id.saturating_sub(1)) % 2
                                    == cur_col
                            })
                            .or_else(|| (state.selected_option + 1 < count).then_some(state.selected_option + 1));
                        if let Some(n) = next {
                            state.selected_option = n;
                        }
                    }
                } else {
                    let row_step = cols;
                    if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
                        state.selected_option = state.selected_option.saturating_sub(row_step);
                    } else if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
                        state.selected_option = (state.selected_option + row_step).min(count - 1);
                    }
                }
                state.clamp_option_cursor(launch);
                if is_legacy && (moved_by_key || state.selected_option != prev_selected) {
                    if let Some(g) = game.as_deref_mut() {
                        // Legacy MCM §2.3 requires `_optionID = 0` for disabled (`_enable == 0/2`)
                        // and non-selectable header/spacer rows.
                        let hover_id = legacy_hover_id(state, state.selected_option);
                        McmDriver::hover_option(g, hover_id);
                    }
                }
                if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
                    activate_selected_option(cfg, state, launch, game, commands);
                }
            }
        }
        _ => {}
    }
    false
}

/// Compute the legacy MCM `_optionID` to publish for row `idx` (`0` for disabled `_enable == 2`
/// or non-selectable Header/Spacer rows per `docs/spec-notes/mcm.md` §2.3) [design].
fn legacy_hover_id(state: &NativeMcmState, idx: usize) -> u8 {
    state
        .legacy_snapshot
        .options
        .get(idx)
        .filter(|opt| {
            opt.enabled
                && !opt.visible_disabled
                && !matches!(opt.kind, McmOptionType::Header | McmOptionType::Spacer)
        })
        .map_or(0, |opt| opt.id)
}

/// Root marker for the Native MCM Bevy UI overlay spawned on `Page::Mods`.
#[derive(Component)]
pub struct NativeModsRoot;

/// Dedicated Bevy input system for Native MCM while `Page::Mods` is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn native_mods_input_system(
    cfg: Res<NativeMcmConfig>,
    paused: Res<Paused>,
    mut page: ResMut<Page>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    scroll: Option<Res<AccumulatedMouseScroll>>,
    search_keys: Option<Res<SearchKeys>>,
    mut state: ResMut<NativeMcmState>,
    launch: Option<Res<Launch>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    clicks: Query<(&PointerState, &NativeMcmButton), Changed<PointerState>>,
    all_buttons: Query<(&PointerState, &NativeMcmButton)>,
    tracks: Query<(&NativeMcmButton, &RelativeCursorPosition)>,
    mut commands: Commands,
) {
    if !cfg.enabled || !paused.0 || *page != Page::Mods {
        return;
    }

    with_live_game(script.as_deref_mut(), sim.as_deref_mut(), |mut game| {
        let mut close_page = false;
        let mut click_handled = false;

        // Track actual pointer hover transitions across option rows (comparing against
        // `last_pointer_hover` so stationary pointers across overlay redraws never overwrite
        // keyboard hover, and leaving all option rows clears `_optionID` to `0`) [design].
        let current_hover = all_buttons.iter().find_map(|(pointer, btn)| match (pointer, btn) {
            (PointerState::Hovered | PointerState::Pressed, NativeMcmButton::OptionRow(idx)) => Some(*idx),
            _ => None,
        });
        if current_hover != state.last_pointer_hover {
            state.last_pointer_hover = current_hover;
            if !state.modal_open()
                && matches!(state.mods.get(state.selected_mod), Some(ModSource::LegacyMcm { .. }))
            {
                if let Some(g) = game.as_deref_mut() {
                    let hover_id = current_hover.map_or(0, |idx| legacy_hover_id(&state, idx));
                    McmDriver::hover_option(g, hover_id);
                }
            }
        }

        // Handle pointer clicks via the exact same shared helpers as keyboard input.
        for (pointer, btn) in &clicks {
            if *pointer != PointerState::Pressed {
                continue;
            }
            match *btn {
                NativeMcmButton::ModRow(idx) => {
                    if state.modal_open() {
                        continue;
                    }
                    select_mod_at(&mut state, idx, game.as_deref_mut());
                    state.focus = NativeMcmFocus::Options;
                }
                NativeMcmButton::SubMenuTab(tab_idx) => {
                    if state.modal_open() {
                        continue;
                    }
                    select_submenu_at(&mut state, tab_idx, game.as_deref_mut());
                    state.focus = NativeMcmFocus::Options;
                }
                NativeMcmButton::OptionRow(idx) => {
                    if state.modal_open() {
                        continue;
                    }
                    state.selected_option = idx;
                    state.focus = NativeMcmFocus::Options;
                    state.clamp_option_cursor(launch.as_deref());
                    activate_selected_option(
                        &cfg,
                        &mut state,
                        launch.as_deref(),
                        game.as_deref_mut(),
                        &mut commands,
                    );
                }
                NativeMcmButton::ListPick(idx) => {
                    let Some(draft) = state.list_draft.as_ref() else {
                        continue;
                    };
                    if !draft.items.get(idx).is_some_and(|(_, _, enabled)| *enabled) {
                        continue;
                    }
                    if let Some(mut draft) = state.list_draft.take() {
                        draft.cursor = idx;
                        commit_list_draft(&cfg, &mut state, draft, game.as_deref_mut(), &mut commands);
                    }
                }
                NativeMcmButton::SearchBox => {
                    if state.modal_open() {
                        continue;
                    }
                    state.focus = NativeMcmFocus::Search;
                }
                NativeMcmButton::Defaults => {
                    if state.modal_open() {
                        continue;
                    }
                    reset_active_defaults(&cfg, &mut state, launch.as_deref(), game.as_deref_mut(), &mut commands);
                }
                NativeMcmButton::Back => {
                    if state.modal_open() {
                        cancel_active_modal(&mut state, game.as_deref_mut());
                    } else {
                        close_page = true;
                    }
                }
                NativeMcmButton::ScaleTrack(ch) => {
                    let st = &mut *state;
                    if let Some(draft) = st.scale_draft.as_mut() {
                        let was_waiting = draft.awaiting_default
                            && draft.json_target.is_none()
                            && draft.codemod_target.is_none();
                        draft.awaiting_default = false;
                        draft.default_wait_frames = 0;
                        st.dragging_slider = Some(ch);
                        if let Some(pos) = tracks
                            .iter()
                            .find(|(b, _)| **b == NativeMcmButton::ScaleTrack(ch))
                            .and_then(|(_, rel)| rel.normalized)
                        {
                            draft.set_fraction(ch, pos.x + 0.5);
                        }
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
                NativeMcmButton::ScaleStep(ch, dir) => {
                    if let Some(draft) = state.scale_draft.as_mut() {
                        let was_waiting = draft.awaiting_default
                            && draft.json_target.is_none()
                            && draft.codemod_target.is_none();
                        draft.awaiting_default = false;
                        draft.default_wait_frames = 0;
                        let mult = if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) { 10.0 } else { 1.0 };
                        draft.step_channel(ch, f64::from(dir) * mult);
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
                NativeMcmButton::ColorTrack(ch) => {
                    let st = &mut *state;
                    if let Some(draft) = st.color_draft.as_mut() {
                        let was_waiting = draft.awaiting_default && draft.json_target.is_none();
                        st.dragging_slider = Some(ch);
                        if let Some(pos) = tracks
                            .iter()
                            .find(|(b, _)| **b == NativeMcmButton::ColorTrack(ch))
                            .and_then(|(_, rel)| rel.normalized)
                        {
                            draft.set_channel_fraction(ch, pos.x + 0.5);
                        }
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
                NativeMcmButton::ColorStep(ch, dir) => {
                    if let Some(draft) = state.color_draft.as_mut() {
                        let was_waiting = draft.awaiting_default && draft.json_target.is_none();
                        let mult = if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) { 10 } else { 1 };
                        draft.step_channel(ch, dir * mult);
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
                NativeMcmButton::ColorPreset(idx) => {
                    if let Some(draft) = state.color_draft.as_mut() {
                        let was_waiting = draft.awaiting_default && draft.json_target.is_none();
                        draft.set_preset(idx);
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
                NativeMcmButton::ModalAccept => match state.focus {
                    NativeMcmFocus::ScaleModal => {
                        if state.scale_draft.as_ref().is_some_and(|d| !d.awaiting_default) {
                            if let Some(committed) = state.scale_draft.take() {
                                commit_scale_draft(&cfg, &mut state, committed, game.as_deref_mut(), &mut commands);
                            }
                        }
                    }
                    NativeMcmFocus::ColorModal => {
                        if state.color_draft.as_ref().is_some_and(ColorDraft::can_accept) {
                            if let Some(committed) = state.color_draft.take() {
                                commit_color_draft(&cfg, &mut state, committed, game.as_deref_mut());
                            }
                        }
                    }
                    NativeMcmFocus::TextModal => {
                        if let Some(committed) = state.text_draft.take() {
                            codemod_settings::queue_config(&mut commands, committed.id, committed.key, committed.value);
                            state.focus = NativeMcmFocus::Options;
                        }
                    }
                    NativeMcmFocus::ListModal => {
                        if let Some(committed) = state.list_draft.take() {
                            commit_list_draft(&cfg, &mut state, committed, game.as_deref_mut(), &mut commands);
                        }
                    }
                    _ => {}
                },
                NativeMcmButton::ModalDefault => match state.focus {
                    NativeMcmFocus::ScaleModal => {
                        if let Some(draft) = state.scale_draft.as_mut() {
                            if draft.json_target.is_none() && draft.codemod_target.is_none() {
                                if let Some(g) = game.as_deref_mut() {
                                    McmDriver::default_scale(g);
                                    draft.awaiting_default = true;
                                    draft.default_wait_frames = 0;
                                }
                            } else {
                                draft.reset_to_default();
                            }
                        }
                    }
                    NativeMcmFocus::ColorModal => {
                        if let Some(draft) = state.color_draft.as_mut() {
                            if draft.json_target.is_none() {
                                if let Some(g) = game.as_deref_mut() {
                                    McmDriver::default_scale(g);
                                    draft.awaiting_default = true;
                                    draft.default_wait_frames = 0;
                                }
                            } else {
                                draft.reset_to_default();
                            }
                        }
                    }
                    _ => {}
                },
                NativeMcmButton::ModalCancel => {
                    cancel_active_modal(&mut state, game.as_deref_mut());
                }
            }
            click_handled = true;
            break;
        }

        // Continuous mouse drag on graphical slider tracks (ScaleModal & ColorModal)
        if let Some(ch) = state.dragging_slider {
            let held = mouse.as_deref().is_some_and(|m| m.pressed(MouseButton::Left));
            if !held {
                state.dragging_slider = None;
            } else if state.focus == NativeMcmFocus::ScaleModal {
                if let Some(pos) = tracks
                    .iter()
                    .find(|(b, _)| **b == NativeMcmButton::ScaleTrack(ch))
                    .and_then(|(_, rel)| rel.normalized)
                {
                    if let Some(draft) = state.scale_draft.as_mut() {
                        let was_waiting = draft.awaiting_default
                            && draft.json_target.is_none()
                            && draft.codemod_target.is_none();
                        draft.awaiting_default = false;
                        draft.default_wait_frames = 0;
                        draft.set_fraction(ch, pos.x + 0.5);
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
            } else if state.focus == NativeMcmFocus::ColorModal {
                if let Some(pos) = tracks
                    .iter()
                    .find(|(b, _)| **b == NativeMcmButton::ColorTrack(ch))
                    .and_then(|(_, rel)| rel.normalized)
                {
                    if let Some(draft) = state.color_draft.as_mut() {
                        let was_waiting = draft.awaiting_default && draft.json_target.is_none();
                        draft.set_channel_fraction(ch, pos.x + 0.5);
                        if was_waiting {
                            if let Some(g) = game.as_deref_mut() {
                                McmDriver::clear_default_scale(g);
                            }
                        }
                    }
                }
            } else {
                state.dragging_slider = None;
            }
        }

        // Capture mouse button (256..=260) and wheel (264/265) scancodes while KeybindModal is open
        if !click_handled && state.focus == NativeMcmFocus::KeybindModal {
            let mut captured_dx = None;
            if let Some(m) = mouse.as_deref() {
                for &mb in m.get_just_pressed() {
                    if let Some(dx) = mouse_button_to_dx_scancode(mb) {
                        captured_dx = Some(dx);
                        break;
                    }
                }
            }
            if captured_dx.is_none() {
                if let Some(sc) = scroll.as_deref() {
                    if sc.delta.y > 0.0 {
                        captured_dx = Some(264);
                    } else if sc.delta.y < 0.0 {
                        captured_dx = Some(265);
                    }
                }
            }
            if let Some(dx) = captured_dx {
                commit_keybind_scancode(&cfg, &mut state, dx, game.as_deref_mut(), &mut commands);
                return;
            }
        }

        if close_page {
            info!("pause menu: native mods page closed");
            *page = Page::Main;
            keys.clear_just_pressed(KeyCode::Escape);
            keys.clear_just_pressed(KeyCode::Backspace);
            return;
        }

        let typed: &[SearchKey] = search_keys.as_deref().map_or(&[], |k| k.0.as_slice());
        let was_modal_or_opts = state.modal_open() || matches!(state.focus, NativeMcmFocus::Options | NativeMcmFocus::Search);
        if handle_input(
            &cfg,
            &keys,
            typed,
            &mut state,
            launch.as_deref(),
            game,
            &mut commands,
        ) {
            info!("pause menu: native mods page closed");
            *page = Page::Main;
            keys.clear_just_pressed(KeyCode::Escape);
            keys.clear_just_pressed(KeyCode::Backspace);
        } else if was_modal_or_opts {
            keys.clear_just_pressed(KeyCode::Escape);
            keys.clear_just_pressed(KeyCode::Backspace);
        }
    });
}

/// Dedicated Bevy UI draw system for Native MCM while `Page::Mods` is open.
/// Reads `state.active_json_values` populated by `sync_native_mcm` (zero per-frame INI disk I/O)
/// and resolves legacy MCM option/banner textures through [`crate::interface::Pictures`]
/// (supporting `textures\`-relative paths and texture atlases), invalidating the cache on
/// runtime/session replacement [design].
#[derive(Default)]
pub(super) struct NativeMcmPictureCache {
    session: Option<(u64, u64)>,
    loaded: bool,
    pictures: crate::interface::Pictures,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_native_mods_overlay(
    cfg: Res<NativeMcmConfig>,
    paused: Res<Paused>,
    page: Res<Page>,
    state: Res<NativeMcmState>,
    launch: Option<Res<Launch>>,
    look: Option<Res<PauseLook>>,
    data: Option<Res<nvf_assets::GameData>>,
    mut images: Option<ResMut<Assets<Image>>>,
    bc: Option<Res<bevy::image::CompressedImageFormatSupport>>,
    mut pics: Local<NativeMcmPictureCache>,
    existing: Query<Entity, With<NativeModsRoot>>,
    mut commands: Commands,
) {
    for e in &existing {
        commands.entity(e).despawn();
    }
    if !cfg.enabled || !paused.0 || *page != Page::Mods {
        return;
    }
    let Some(look) = look.as_deref() else {
        return;
    };
    if !pics.loaded || pics.session != state.last_session {
        pics.session = state.last_session;
        pics.loaded = true;
        pics.pictures = crate::interface::Pictures::load(data.as_deref());
    }
    let mut textures = std::collections::HashMap::new();
    let bc_ok = crate::interface::bc_supported(bc.as_deref());
    if let Some(imgs) = images.as_deref_mut() {
        let mut resolve_tex = |raw_path: &str| {
            let norm = normalize_interface_picture_path(raw_path);
            if textures.contains_key(&norm) {
                return;
            }
            if let Some(pic) = pics.pictures.picture(&norm, data.as_deref(), imgs, bc_ok) {
                textures.insert(norm, pic);
            }
        };
        if let Some(banner) = state.legacy_snapshot.banner_image.as_deref() {
            resolve_tex(banner);
        }
        for opt in &state.legacy_snapshot.options {
            if let Some(img) = opt.image.as_deref() {
                resolve_tex(img);
            }
        }
    }
    let f = &look.faces;
    let lb = ListBox { left: -560.0, width: 920.0 };
    commands
        .spawn((
            NativeModsRoot,
            crate::interface::over_spread_view(full(), crate::interface::MIDDLE, true),
            BackgroundColor(Color::BLACK.with_alpha(0.72)),
            GlobalZIndex(113),
        ))
        .with_children(|root| {
            draw(root, f, lb, &state, launch.as_deref(), &state.active_json_values, &textures);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_hooks::{
        CodemodSession, CodemodSettingsRowView, ConfigKeyView, ConfigSchemaView, ConfigValueView,
        ConfigWidgetView, LaunchHooks, SavedCodemods,
    };
    use crate::script::ScriptState;
    use crate::sim::SimState;
    use crate::tiles::mods as tile_mods;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_esm::raw::{write_subrecords, Subrecord};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_game::game::RunCtx;
    use fnv_game::GameData as ScriptGameData;
    use fnv_game::mcm_shim::{
        effective_mcm_mod_index, should_suppress_quest, should_suppress_scriptrunner_file,
        synthetic_form_sig, synthetic_global_value, LegacyMcmMod, SYNTHETIC_MCM_MODS_LIST,
        SYNTHETIC_MCM_VERSION_GLOBAL,
    };
    use fnv_script::vm::XVal;
    use fnv_script::FunctionTable;
    use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World as SimWorld};
    use fnv_ui::MemSource;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Mutex};

    struct MockLaunchEntry {
        name: String,
        can_configure: bool,
        schema: ConfigSchemaView,
    }

    struct MockLaunchInner {
        mods: BTreeMap<String, MockLaunchEntry>,
        values: BTreeMap<(String, String), String>,
    }

    struct MockLaunchHooks(Mutex<MockLaunchInner>);

    impl MockLaunchHooks {
        fn build(entries: Vec<(&str, &str, bool, BTreeMap<String, ConfigKeyView>)>) -> Launch {
            let mut mods = BTreeMap::new();
            for (id, name, can_configure, keys) in entries {
                mods.insert(
                    id.to_owned(),
                    MockLaunchEntry {
                        name: name.to_owned(),
                        can_configure,
                        schema: ConfigSchemaView { keys },
                    },
                );
            }
            Launch(Arc::new(Self(Mutex::new(MockLaunchInner {
                mods,
                values: BTreeMap::new(),
            }))))
        }
    }

    fn key_default_str(v: &ConfigValueView) -> String {
        match v {
            ConfigValueView::Bool(b) => b.to_string(),
            ConfigValueView::Text(s) => s.clone(),
            ConfigValueView::Int(i) => i.to_string(),
            ConfigValueView::Float(f) => f.to_string(),
        }
    }

    impl LaunchHooks for MockLaunchHooks {
        fn start_session(&self, _: SavedCodemods, _: &mut fnv_game::Game<'_>) -> Option<Box<dyn CodemodSession>> { None }
        fn restore_bridges_from_save(&self, _: &SavedCodemods) {}
        fn plan_runtime_forms_restore(&self, _: &fnv_save::RuntimeFormsSection) -> (BTreeMap<u32, u32>, BTreeSet<u32>) { Default::default() }
        fn menu_source(&self, base: Box<dyn fnv_ui::Source + Send + Sync>) -> Box<dyn fnv_ui::Source + Send + Sync> { base }
        fn load_menu_warnings(&self, _: Option<&ScriptState>, _: &fnv_save::SaveHeader) -> Vec<String> { Vec::new() }
        fn package_rows(&self) -> usize { self.0.lock().unwrap().mods.len() }
        fn settings_rows(&self) -> Vec<CodemodSettingsRowView> { Vec::new() }
        fn permissions_for(&self, _: &str) -> String { String::new() }
        fn network_approval_info(&self, _: &str) -> Option<(String, String)> { None }
        fn configurable_codemods(&self) -> Vec<(String, String)> {
            self.0
                .lock()
                .unwrap()
                .mods
                .iter()
                .filter(|(_, e)| e.can_configure && !e.schema.keys.is_empty())
                .map(|(id, e)| (id.clone(), e.name.clone()))
                .collect()
        }
        fn can_configure(&self, id: &str) -> bool {
            self.0.lock().unwrap().mods.get(id).is_some_and(|e| e.can_configure)
        }
        fn schema_view(&self, id: &str) -> Option<ConfigSchemaView> {
            self.0.lock().unwrap().mods.get(id).map(|e| e.schema.clone())
        }
        fn configurable_value(&self, id: &str, key: &str, setting: &ConfigKeyView) -> String {
            self.0
                .lock()
                .unwrap()
                .values
                .get(&(id.to_owned(), key.to_owned()))
                .cloned()
                .unwrap_or_else(|| key_default_str(&setting.default))
        }
        fn set_enabled_in_world(&self, _: &mut World, _: &str, _: Option<&str>) -> (std::io::Result<()>, bool) { (Ok(()), false) }
        fn change_config_in_world(&self, _: &mut World, id: &str, key: &str, value: &str) -> std::io::Result<()> {
            self.0.lock().unwrap().values.insert((id.to_owned(), key.to_owned()), value.to_owned());
            Ok(())
        }
        fn set_network_approved_in_world(&self, _: &mut World, _: &str, _: Option<&str>) -> std::io::Result<()> { Ok(()) }
    }

    fn mock_key(
        default: ConfigValueView,
        min: Option<ConfigValueView>,
        max: Option<ConfigValueView>,
        label: Option<&str>,
        widget: Option<ConfigWidgetView>,
    ) -> ConfigKeyView {
        ConfigKeyView {
            default,
            min,
            max,
            label: label.map(str::to_owned),
            category: None,
            description: None,
            restart_required: false,
            widget,
        }
    }

    fn launch_value(app: &App, id: &str, key: &str) -> String {
        let launch = app.world().resource::<Launch>();
        let schema = launch.0.schema_view(id).unwrap();
        launch.0.configurable_value(id, key, &schema.keys[key])
    }

    fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
        Subrecord { sig: *sig, data, extended: false }
    }

    fn z(s: &str) -> Vec<u8> {
        [s.as_bytes(), &[0]].concat()
    }

    fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
        let payload = write_subrecords(subs);
        [&sig[..], &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
    }

    fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
    }

    fn tes4() -> Vec<u8> {
        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let payload = write_subrecords(&[sub(b"HEDR", hedr)]);
        [&b"TES4"[..], &(payload.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
    }

    fn make_runtime_from_plugins(plugins: &[Plugin], native_mcm: bool) -> ScriptState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let lo = LoadOrder::new(plugins).unwrap();
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let forms: &'static FormStore = Box::leak(Box::new(FormStore::build(&lo, &schema)));
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::build(&lo, &schema)));
        let data: &'static ScriptGameData = Box::leak(Box::new(ScriptGameData::build(
            &lo,
            &schema,
            FunctionTable::load(&functions).unwrap(),
            &json,
            refs,
        )));
        let mut sim = SimState { forms, refs, world: SimWorld::new(forms, refs, SimConfig::default()) };
        let mut state = ScriptState::over_no_plugins();
        state.rt = None;
        let rt = state.init_runtime_with_native_mcm(data, &mut sim, false, None, false, native_mcm);
        state.rt = Some(rt);
        state
    }

    fn eval(g: &mut fnv_game::Game<'_>, expr: &str) -> XVal {
        g.run_query(
            &format!("scn NvfPlayEval\nBegin Function {{}}\nSetFunctionValue ({expr})\nEnd\n"),
            RunCtx::default(),
        )
        .unwrap()
    }

    #[test]
    fn production_default_config_leaves_zero_mod_runtime_vanilla_unchanged() {
        // High 1: default NativeMcmConfig is OFF; production init_runtime keeps GameConfig::native_mcm = false
        // and zero-mod scripts observe MCM absent (GetModIndex=255, IsModLoaded=0, BuildRef=0).
        let cfg = NativeMcmConfig::default();
        assert!(!cfg.enabled);
        assert!(!NativeMcmConfig::from_run(None, &SettingsFile(None)).enabled);

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], cfg.enabled);
        let g = &mut script.rt.as_mut().unwrap().game;
        assert!(!g.cfg.native_mcm);
        assert_eq!(effective_mcm_mod_index(g), None);
        assert_eq!(synthetic_form_sig(g, SYNTHETIC_MCM_MODS_LIST), None);
        assert_eq!(synthetic_global_value(g, SYNTHETIC_MCM_VERSION_GLOBAL), None);
        assert_eq!(eval(g, r#"GetModIndex "The Mod Configuration Menu.esp""#).num().unwrap(), 255.0);
        assert_eq!(eval(g, r#"IsModLoaded "The Mod Configuration Menu.esp""#).num().unwrap(), 0.0);
        assert_eq!(eval(g, "BuildRef 254 2790"), XVal::Ref(0));
        assert!(g.ui_tree.find_tile("StartMenu/MCM").is_none());

        let mut app = App::new();
        app.insert_resource(cfg)
            .insert_resource(Paused(true))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(script);
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(!app.world().resource::<ModsEntry>().0);
    }

    #[test]
    fn disabled_native_mcm_config_restores_real_legacy_mcm_path() {
        // High 2: INI/env config resolution + disabled mode preserves external MCM ESP, XML, and scripts.
        let tmp = tempfile::tempdir().unwrap();
        let ini_path = tmp.path().join("NVForever.ini");
        std::fs::write(&ini_path, "[UI]\nNativeMCM=1\n").unwrap();
        assert!(NativeMcmConfig::from_run(None, &SettingsFile(Some(ini_path.clone()))).enabled);
        assert!(!NativeMcmConfig::from_run(Some("0"), &SettingsFile(Some(ini_path))).enabled);

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mcm_quest = record(
            b"QUST",
            0x0800,
            &[sub(b"EDID", z("MCM")), sub(b"DATA", vec![1, 0, 0, 0, 0, 0, 0, 0])],
        );
        let mcm_esp = Plugin::parse(
            &[tes4(), top(b"QUST", &mcm_quest)].concat(),
            "The Mod Configuration Menu.esp".into(),
        )
        .unwrap();

        let cfg = NativeMcmConfig { enabled: false, data_dir: None, config_dir: None, allow_home_writes: false };
        let mut script = make_runtime_from_plugins(&[base, mcm_esp], cfg.enabled);
        let g = &mut script.rt.as_mut().unwrap().game;
        assert!(!g.cfg.native_mcm);
        assert!(!should_suppress_quest(g, FormId(0x0100_0800)));
        assert!(!should_suppress_scriptrunner_file(g.cfg.native_mcm, "nvse/plugins/scripts/gr_mcmextender.txt"));

        // Mount an external legacy StartMenu/MCM (WITHOUT _nvf_virtual_mcm marker).
        let xml = r#"<menu name="StartMenu"><class>&StartMenu;</class><rect name="NOGLOW_BRANCH"><rect name="main_container"></rect></rect><rect name="MCM"><_Menu>0</_Menu><hotrect name="MCM_Trigger"><_clicked>0</_clicked></hotrect></rect></menu>"#;
        let src = MemSource::default().with("menus\\options\\start_menu.xml", xml);
        g.ui_tree.load_menu(&src, "menus\\options\\start_menu.xml").unwrap();

        let mut page = tile_mods::ModsPage::default();
        tile_mods::tick(g, &mut page);
        // Legacy path does NOT mark mcm_open=true prematurely on frame 1 and does NOT install virtual MCM!
        assert!(!page.mcm_open);
        let mcm_tile = g.ui_tree.find_tile("StartMenu/MCM").unwrap();
        assert!(g.ui_tree.tile(mcm_tile).get("_nvf_virtual_mcm").is_none());

        // Legacy close unloads StartMenu (native close keeps virtual tree mounted).
        tile_mods::close(g, &mut page);
        assert!(g.ui_tree.menu("StartMenu").is_none());
    }

    #[test]
    fn unified_rail_combines_and_filters_legacy_and_json_mods() {
        let mut st = NativeMcmState::default();
        st.legacy_snapshot.mods.push(LegacyMcmMod {
            form: FormId(0x0100_0A00),
            name: "Just Assorted Mods".into(),
            mod_index: 1,
            mod_index2: 0,
        });
        st.json_mods.push(McmJsonMod {
            mod_name: "EFOV".into(),
            display_name: "Enhanced FOV".into(),
            description: String::new(),
            save_file: None,
            requirements: vec![],
            submenus: vec![],
        });
        st.rebuild_mod_list(None);
        assert_eq!(st.mods.len(), 2);
        assert_eq!(st.mods[0].display_name(), "Enhanced FOV");
        assert_eq!(st.mods[0].tag(), "JSON");
        assert_eq!(st.mods[1].display_name(), "Just Assorted Mods");
        assert_eq!(st.mods[1].tag(), "MCM");

        st.search = "fov".into();
        assert_eq!(st.filtered_mod_indices(), vec![0]);
    }

    #[test]
    fn scale_draft_rejects_invalid_bounds_and_never_panics_on_step() {
        // High 4: reversed, NaN, infinite bounds, and non-positive steps are rejected gracefully.
        assert!(scale_draft_from_json(
            "Reversed",
            "",
            &McmJsonScale { min: 100.0, max: 10.0, increment: 1.0, decimals: 0 },
            50.0,
            (0, 0, 0),
        )
        .is_none());
        assert!(scale_draft_from_json(
            "NaN",
            "",
            &McmJsonScale { min: f64::NAN, max: 10.0, increment: 1.0, decimals: 0 },
            5.0,
            (0, 0, 0),
        )
        .is_none());
        assert!(scale_draft_from_json(
            "Inf",
            "",
            &McmJsonScale { min: 0.0, max: f64::INFINITY, increment: 1.0, decimals: 0 },
            5.0,
            (0, 0, 0),
        )
        .is_none());
        assert!(scale_draft_from_json(
            "ZeroStep",
            "",
            &McmJsonScale { min: 0.0, max: 10.0, increment: 0.0, decimals: 0 },
            5.0,
            (0, 0, 0),
        )
        .is_none());

        // Stepping a manually malformed draft must be a safe no-op, never panicking f64::clamp.
        let mut malformed = ScaleDraft {
            option_id: 0,
            title: "Bad".into(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: [String::new(), String::new(), String::new()],
            values: [50.0, 0.0, 0.0],
            mins: [100.0, 0.0, 0.0],
            maxs: [10.0, 0.0, 0.0],
            increments: [1.0, 1.0, 1.0],
            decimals: [0, 0, 0],
            suffix: String::new(),
            json_target: None,
            codemod_target: None,
            default_value: None,
            default_values: None,
            awaiting_default: false,
            default_wait_frames: 0,
            dirty_channels: [false; 3],
        };
        malformed.step(1.0);
        assert_eq!(malformed.values[0], 50.0);

        let mut valid = scale_draft_from_json(
            "FOV",
            " deg",
            &McmJsonScale { min: 60.0, max: 120.0, increment: 2.5, decimals: 1 },
            118.0,
            (0, 0, 0),
        )
        .expect("valid scale");
        valid.step(1.0);
        assert_eq!(valid.values[0], 120.0);
        valid.step(-1.0);
        assert_eq!(valid.values[0], 117.5);
    }

    #[test]
    fn json_discovery_defers_filtering_until_runtime_exists() {
        // M1: json_loaded must stay false when ScriptState has no runtime; once runtime arrives,
        // requirements_met filters out mods with unmet plugins/DLLs.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::write(
            mcm_dir.join("Valid.json"),
            r#"{"modName":"Valid","displayName":"Valid Mod","requirements":[{"type":"plugin","file":"FalloutNV.esm"}],"submenus":{}}"#,
        )
        .unwrap();
        std::fs::write(
            mcm_dir.join("Missing.json"),
            r#"{"modName":"Missing","displayName":"Missing Req","requirements":[{"type":"plugin","file":"DoesNotExist.esp"}],"submenus":{}}"#,
        )
        .unwrap();

        let mut app = App::new();
        let mut empty_script = ScriptState::over_no_plugins();
        empty_script.rt = None;
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: Some(tmp.path().to_path_buf()), config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(false))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(empty_script);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(!app.world().resource::<NativeMcmState>().json_loaded);
        assert!(app.world().resource::<NativeMcmState>().json_mods.is_empty());

        // Now provide the live runtime with FalloutNV.esm -> discovery runs & filters accurately.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let live_script = make_runtime_from_plugins(&[base], true);
        app.insert_resource(live_script);
        app.world_mut().run_system_once(sync_native_mcm).unwrap();

        let st = app.world().resource::<NativeMcmState>();
        assert!(st.json_loaded);
        assert_eq!(st.json_mods.len(), 1);
        assert_eq!(st.json_mods[0].mod_name, "Valid");
        assert!(app.world().resource::<ModsEntry>().0);
    }

    #[test]
    fn mods_entry_single_owner_handles_wasm_only_empty_disabled_and_removed_mods() {
        // M3: ModsEntry turns true for WASM-only, clears back to false when removed, and stays untouched when disabled.
        let tmp = tempfile::tempdir().unwrap();
        let launch = MockLaunchHooks::build(vec![(
            "wasm-only",
            "Wasm Only",
            true,
            BTreeMap::from([(
                "val".into(),
                mock_key(ConfigValueView::Int(1), None, None, None, None),
            )]),
        )]);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: Some(tmp.path().to_path_buf()), config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(launch);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(app.world().resource::<ModsEntry>().0, "WASM-only install must expose ModsEntry");

        // Remove all WASM packages -> ModsEntry must clear back to false.
        app.world_mut().remove_resource::<Launch>();
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(!app.world().resource::<ModsEntry>().0, "empty install must clear ModsEntry to false");

        // When disabled, sync_native_mcm must not overwrite an existing ModsEntry.
        app.world_mut().resource_mut::<ModsEntry>().0 = true;
        app.world_mut().resource_mut::<NativeMcmConfig>().enabled = false;
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(app.world().resource::<ModsEntry>().0);
    }

    #[test]
    fn native_lifecycle_opens_and_closes_driver_exactly_once_per_visit() {
        // M4: tiles::mods::tick / close own McmDriver::open & close; sync_native_mcm does NOT duplicate them.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script = make_runtime_from_plugins(&[base], true);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .init_resource::<tile_mods::ModsPage>()
            .insert_resource(script);

        // Before tiles::mods::tick runs, sync_native_mcm alone must NOT open McmDriver (_Menu stays 0).
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_ne!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(1.0));
        }

        // Entering Page::Mods via tiles::mods::tick opens McmDriver exactly once.
        {
            let mut page = tile_mods::ModsPage::default();
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut st.rt.as_mut().unwrap().game;
            tile_mods::tick(g, &mut page);
            assert_eq!(page.frames, 1);
            assert!(page.mcm_open);
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(1.0));
            // Subsequent ticks do not re-open (marker trait written after open stays intact).
            g.ui_tree.set("StartMenu/MCM/_ActiveOption", fnv_ui::Value::Num(7.0));
            tile_mods::tick(g, &mut page);
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ActiveOption"), Some(7.0));
            *app.world_mut().resource_mut::<tile_mods::ModsPage>() = page;
        }
        app.world_mut().run_system_once(sync_native_mcm).unwrap();

        // Leaving Page::Mods: sync_native_mcm clears UI drafts only; does NOT close McmDriver itself.
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(1.0));
        }
        // Single authoritative close via tiles::mods::close closes McmDriver once.
        {
            let mut page = app.world().resource::<tile_mods::ModsPage>().clone();
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut st.rt.as_mut().unwrap().game;
            tile_mods::close(g, &mut page);
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Menu"), Some(0.0));
            assert_eq!(page.frames, 0);
        }
    }

    #[test]
    fn runtime_replacement_and_save_load_reset_all_native_mcm_state() {
        // M5: save-load (session_epoch) and runtime replacement (runtime_id) reset discovery & drafts.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script1 = make_runtime_from_plugins(std::slice::from_ref(&base), true);
        let script2 = make_runtime_from_plugins(&[base], true);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(script1);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.selected_mod = 3;
            st.selected_option = 9;
            st.option_scroll = 4;
            st.awaiting_keybind_json = Some((0, 0, 1));
            st.awaiting_keybind_codemod = Some(("m".into(), "k".into(), true));
            st.text_draft = Some(TextDraft { id: "m".into(), key: "k".into(), title: "T".into(), value: "v".into() });
            st.focus = NativeMcmFocus::TextModal;
        }

        // Simulate committed save load (`session_epoch += 1`).
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().session_epoch += 1;
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let st = app.world().resource::<NativeMcmState>();
            assert_eq!(st.selected_option, 0);
            assert_eq!(st.option_scroll, 0);
            assert!(st.awaiting_keybind_json.is_none());
            assert!(st.awaiting_keybind_codemod.is_none());
            assert!(st.text_draft.is_none());
            assert_eq!(st.focus, NativeMcmFocus::ModRail);
        }

        // Simulate runtime replacement (new game).
        app.world_mut().resource_mut::<NativeMcmState>().option_scroll = 5;
        app.insert_resource(script2);
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(app.world().resource::<NativeMcmState>().option_scroll, 0);
    }

    #[test]
    fn wasm_only_install_edits_bool_choice_slider_text_and_keybind_and_pointer_matches_keyboard() {
        // M6 + M7: shared activation across pointer & keyboard for all WASM setting types + JSON.
        let tmp = tempfile::tempdir().unwrap();
        let launch = MockLaunchHooks::build(vec![(
            "full-wasm",
            "Full Wasm",
            true,
            BTreeMap::from([
                ("a_bool".into(), mock_key(ConfigValueView::Bool(false), None, None, Some("Enable Flag"), None)),
                ("b_choice".into(), mock_key(ConfigValueView::Text("Low".into()), None, None, None, Some(ConfigWidgetView::Choice(vec!["Low".into(), "Medium".into(), "High".into()])))),
                ("c_slider".into(), mock_key(ConfigValueView::Int(50), Some(ConfigValueView::Int(10)), Some(ConfigValueView::Int(100)), None, Some(ConfigWidgetView::Slider { step: 5.0, decimals: 0, suffix: None }))),
                ("d_text".into(), mock_key(ConfigValueView::Text("hello".into()), None, None, None, Some(ConfigWidgetView::Text))),
                ("e_key".into(), mock_key(ConfigValueView::Int(18), None, None, None, Some(ConfigWidgetView::Keybind))),
            ]),
        )]);

        let mut app = App::new();
        let mut state = NativeMcmState::default();
        state.rebuild_mod_list(Some(&launch));
        assert_eq!(state.mods.len(), 1);
        state.focus = NativeMcmFocus::Options;

        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: Some(tmp.path().to_path_buf()), config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .insert_resource(ButtonInput::<KeyCode>::default())
            .init_resource::<SearchKeys>()
            .init_resource::<PauseView>()
            .insert_resource(launch)
            .insert_resource(state);

        // 1. Pointer click on OptionRow(0) -> flips bool false -> true!
        let btn_bool = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_bool);
        assert_eq!(launch_value(&app, "full-wasm", "a_bool"), "true");

        // 2. Pointer click on OptionRow(1) -> opens Choice ListModal; pick index 2 ("High").
        let btn_choice = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(1), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_choice);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        let pick_high = app.world_mut().spawn((Button, NativeMcmButton::ListPick(2), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(pick_high);
        assert_eq!(launch_value(&app, "full-wasm", "b_choice"), "High");

        // 3. Pointer click on OptionRow(2) -> opens ScaleModal; step +5 and commit via Enter!
        let btn_slider = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(2), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_slider);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ScaleModal);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(launch_value(&app, "full-wasm", "c_slider"), "55");

        // 4. Pointer click on OptionRow(3) -> opens TextModal; type "!?" and press Enter!
        let btn_text = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(3), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_text);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::TextModal);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Text("!".into()), SearchKey::Enter];
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<SearchKeys>().0.clear();
        assert_eq!(launch_value(&app, "full-wasm", "d_text"), "hello!");

        // 5. Pointer click on OptionRow(4) -> opens KeybindModal; press Space (DX 0x39 = 57)!
        let btn_key = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(4), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(btn_key);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::KeybindModal);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(launch_value(&app, "full-wasm", "e_key"), "57");
    }

    #[test]
    fn off_page_sync_skips_driver_snapshot_and_ini_cache_avoids_per_frame_reads() {
        // M8: off Page::Mods skips McmDriver::snapshot; on Page::Mods caches INI reads across frames.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        let cfg_dir = tmp.path().join("Config");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("CachedMod.ini"), "[General]\nRate=77\n").unwrap();
        std::fs::write(
            mcm_dir.join("CachedMod.json"),
            r#"{
                "modName": "CachedMod",
                "displayName": "Cached Mod",
                "saveFile": "CachedMod.ini",
                "submenus": {
                    "1": {
                        "listTitle": "Main",
                        "options": {
                            "1": {
                                "title": "Rate",
                                "type": 2,
                                "enable": 1,
                                "vars": [{ "configINI": "General:Rate", "default": 10 }],
                                "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 1 }
                            }
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script = make_runtime_from_plugins(&[base], true);

        let home_tmp = tempfile::tempdir().unwrap();
        let home_cfg_dir = fnv_install::EngineHome::new(home_tmp.path()).mods().join("Config");

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: Some(home_cfg_dir),
            allow_home_writes: false,
        })
            .insert_resource(Paused(false))
            .insert_resource(Page::Main)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .insert_resource(script);

        // Off Page::Mods: ModsEntry is true via lightweight check, but snapshot and INI cache stay untouched.
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert!(app.world().resource::<ModsEntry>().0);
        assert_eq!(app.world().resource::<NativeMcmState>().ini_cache.load_count(), 0);
        assert!(app.world().resource::<NativeMcmState>().active_json_values.is_empty());

        // Enter Page::Mods and sync 5 consecutive frames -> home override (missing) and fallback
        // Data/Config INI are each checked from disk exactly ONCE across all 5 frames.
        app.world_mut().resource_mut::<Paused>().0 = true;
        *app.world_mut().resource_mut::<Page>() = Page::Mods;
        for _ in 0..5 {
            app.world_mut().run_system_once(sync_native_mcm).unwrap();
        }
        let st = app.world().resource::<NativeMcmState>();
        assert_eq!(st.active_json_values, vec![(0, 77.0)]);
        assert_eq!(st.ini_cache.load_count(), 2, "INI files must not be reopened every frame");
    }

    #[test]
    fn option_scrolling_keeps_selected_row_visible_across_long_lists() {
        // M9: scrolling down past MAX_VISIBLE_ROWS and back up keeps selected_option inside viewport.
        let mut st = NativeMcmState::default();
        st.legacy_snapshot.mods.push(LegacyMcmMod {
            form: FormId(0x0100_0A00),
            name: "Long Mod".into(),
            mod_index: 1,
            mod_index2: 0,
        });
        for i in 1..=25u8 {
            st.legacy_snapshot.options.push(fnv_game::mcm_driver::McmOptionRow {
                id: i,
                title: format!("Option {i}"),
                kind: McmOptionType::Toggle,
                enabled: true,
                visible_disabled: false,
                value_text: String::new(),
                value_num: 0.0,
                indent: 0,
                highlight: true,
                prefix: String::new(),
                text_on: "ON".into(),
                text_off: "OFF".into(),
                suffix: String::new(),
                rgb: None,
                color_values: None,
                image: None,
            });
        }
        st.rebuild_mod_list(None);
        st.focus = NativeMcmFocus::Options;

        let cfg = NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false };
        let mut world = World::new();
        for expected in 1..25usize {
            let mut keys = ButtonInput::<KeyCode>::default();
            keys.press(KeyCode::ArrowDown);
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut cmds = Commands::new(&mut queue, &world);
            handle_input(&cfg, &keys, &[], &mut st, None, None, &mut cmds);
            assert_eq!(st.selected_option, expected);
            let vis = st.visible_option_rows();
            assert!(
                st.selected_option >= st.option_scroll && st.selected_option < st.option_scroll + vis,
                "selected {} outside {}..{}",
                st.selected_option,
                st.option_scroll,
                st.option_scroll + vis,
            );
        }
        assert_eq!(st.option_scroll, 25 - MAX_VISIBLE_ROWS);

        for expected in (0..24usize).rev() {
            let mut keys = ButtonInput::<KeyCode>::default();
            keys.press(KeyCode::ArrowUp);
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut cmds = Commands::new(&mut queue, &world);
            handle_input(&cfg, &keys, &[], &mut st, None, None, &mut cmds);
            assert_eq!(st.selected_option, expected);
            let vis = st.visible_option_rows();
            assert!(
                st.selected_option >= st.option_scroll && st.selected_option < st.option_scroll + vis,
                "selected {} outside {}..{}",
                st.selected_option,
                st.option_scroll,
                st.option_scroll + vis,
            );
        }
        assert_eq!(st.option_scroll, 0);
        let _ = &mut world;
    }

    #[test]
    fn dx_scancode_mapping_matches_fnv_keys() {
        assert_eq!(keycode_to_dx_scancode(KeyCode::KeyE), Some(0x12));
        assert_eq!(keycode_to_dx_scancode(KeyCode::Space), Some(0x39));
        assert_eq!(keycode_to_dx_scancode(KeyCode::F5), Some(0x3F));
    }

    #[test]
    fn active_json_submenu_skips_banner_only_splash() {
        let jm = mcm_json::parse_mcm_json(
            r#"{
                "modName": "EFOV",
                "displayName": "Enhanced FOV",
                "submenus": {
                    "0": { "listTitle": "", "enable": 1, "options": { "1": { "title": "", "type": 0, "enable": 1 } } },
                    "1": { "listTitle": "FOV", "enable": 1, "options": { "1": { "title": "1st Person", "type": 2, "enable": 1 } } },
                    "2": { "listTitle": "Misc", "enable": 1, "options": { "1": { "title": "Enable", "type": 5, "enable": 1 } } }
                }
            }"#,
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let (idx0, sm0) = active_json_submenu(&jm, 0).unwrap();
        assert_eq!(idx0, 1);
        assert_eq!(sm0.list_title, "FOV");
        let (idx1, sm1) = active_json_submenu(&jm, 1).unwrap();
        assert_eq!(idx1, 2);
        assert_eq!(sm1.list_title, "Misc");
    }

    #[test]
    fn native_mcm_config_dir_uses_home_not_data_config() {
        let game_tmp = tempfile::tempdir().unwrap();
        let data_dir = game_tmp.path().join("Data");
        let home_tmp = tempfile::tempdir().unwrap();
        let expected_home_cfg = fnv_install::EngineHome::new(home_tmp.path()).mods().join("Config");

        // When home writes are allowed, resolves under <home>/mods/Config (never Data/Config).
        let cfg = NativeMcmConfig {
            enabled: true,
            data_dir: Some(data_dir.clone()),
            config_dir: None,
            allow_home_writes: true,
        };
        let resolved = cfg.config_dir_for_home(Some(home_tmp.path()));
        assert_eq!(resolved.as_deref(), Some(expected_home_cfg.as_path()));
        assert!(!resolved.unwrap().starts_with(&data_dir));
        assert_eq!(cfg.fallback_config_dir().as_deref(), Some(data_dir.join("Config").as_path()));
        assert_eq!(cfg.config_dir_for_home(None), None);

        // Unattended runs without NVFOREVER_HOME (or benchmarks) disable home writes while
        // preserving read-only fallback reads from Data/Config.
        let unattended_no_home = NativeMcmConfig::from_run_with_home_writes(Some("1"), &SettingsFile(None), false);
        assert!(unattended_no_home.enabled);
        assert_eq!(unattended_no_home.config_dir_for_home(Some(home_tmp.path())), None);
        assert_eq!(
            NativeMcmConfig { data_dir: Some(data_dir.clone()), ..unattended_no_home }.fallback_config_dir().as_deref(),
            Some(data_dir.join("Config").as_path()),
        );

        // Unattended with explicit NVFOREVER_HOME permits writes under that home.
        let ini_path = home_tmp.path().join("NVForever.ini");
        std::fs::write(&ini_path, "[UI]\nNativeMCM=1\n").unwrap();
        let unattended_own_home = NativeMcmConfig::from_run_with_home_writes(None, &SettingsFile(Some(ini_path)), true);
        assert!(unattended_own_home.enabled);
        assert_eq!(
            unattended_own_home.config_dir_for_home(Some(home_tmp.path())).as_deref(),
            Some(expected_home_cfg.as_path()),
        );

        // Explicit config_dir override takes precedence even when allow_home_writes is false.
        let override_dir = home_tmp.path().join("custom-config");
        let cfg_override = NativeMcmConfig {
            enabled: true,
            data_dir: Some(data_dir),
            config_dir: Some(override_dir.clone()),
            allow_home_writes: false,
        };
        assert_eq!(cfg_override.config_dir_for_home(Some(home_tmp.path())).as_deref(), Some(override_dir.as_path()));
    }

    #[test]
    fn saving_json_option_writes_to_home_config_and_leaves_data_config_untouched() {
        let game_tmp = tempfile::tempdir().unwrap();
        let data_dir = game_tmp.path().join("Data");
        let mcm_dir = data_dir.join("MCM");
        let data_cfg_dir = data_dir.join("Config");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::create_dir_all(&data_cfg_dir).unwrap();

        let original_ini = "[General]\nRate=77\nKeep=42\n";
        let data_ini = data_cfg_dir.join("DemoMenu.ini");
        std::fs::write(&data_ini, original_ini).unwrap();
        std::fs::write(
            mcm_dir.join("DemoMenu.json"),
            r#"{
                "modName": "DemoMenu",
                "displayName": "Demo Menu",
                "saveFile": "DemoMenu.ini",
                "submenus": {
                    "1": {
                        "listTitle": "Main",
                        "options": {
                            "1": {
                                "title": "Rate",
                                "type": 2,
                                "enable": 1,
                                "vars": [{ "configINI": "General:Rate", "default": 10 }],
                                "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 1 }
                            },
                            "2": {
                                "title": "Keep",
                                "type": 2,
                                "enable": 1,
                                "vars": [{ "configINI": "General:Keep", "default": 5 }],
                                "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 1 }
                            }
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        let home_tmp = tempfile::tempdir().unwrap();
        let home_cfg_dir = fnv_install::EngineHome::new(home_tmp.path()).mods().join("Config");
        let cfg = NativeMcmConfig {
            enabled: true,
            data_dir: Some(data_dir),
            config_dir: Some(home_cfg_dir.clone()),
            allow_home_writes: false,
        };

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], true);
        let mods = mcm_json::discover_mcm_json_mods(&cfg.resolved_data_dir().unwrap());
        let jm = &mods[0];
        let opt_rate = &jm.submenus[0].options[0];
        let opt_keep = &jm.submenus[0].options[1];
        let g = &mut script.rt.as_mut().unwrap().game;
        let mut cache = IniCache::default();

        // Read-only fallback reads initial values from Data/Config.
        assert_eq!(
            mcm_json::read_option_value_cached_with_fallback(
                g,
                jm.save_file.as_deref(),
                opt_rate,
                cfg.config_dir().as_deref(),
                cfg.fallback_config_dir().as_deref(),
                &mut cache,
            ),
            77.0
        );

        // Write goes ONLY into NVForever's home config directory.
        mcm_json::write_option_value_cached(
            g,
            jm.save_file.as_deref(),
            opt_rate,
            91.0,
            cfg.config_dir().as_deref(),
            &mut cache,
        );
        let home_ini = home_cfg_dir.join("DemoMenu.ini");
        assert!(home_ini.exists(), "expected override INI inside home config dir");
        assert_eq!(mcm_json::read_ini_f64(&home_ini, "General:Rate"), Some(91.0));
        assert_eq!(
            std::fs::read_to_string(&data_ini).unwrap(),
            original_ini,
            "game Data/Config INI must remain untouched"
        );

        // Home override wins for Rate; read-only fallback still supplies Keep.
        assert_eq!(
            mcm_json::read_option_value_cached_with_fallback(
                g,
                jm.save_file.as_deref(),
                opt_rate,
                cfg.config_dir().as_deref(),
                cfg.fallback_config_dir().as_deref(),
                &mut cache,
            ),
            91.0
        );
        assert_eq!(
            mcm_json::read_option_value_cached_with_fallback(
                g,
                jm.save_file.as_deref(),
                opt_keep,
                cfg.config_dir().as_deref(),
                cfg.fallback_config_dir().as_deref(),
                &mut cache,
            ),
            42.0
        );
    }

    fn pointer_mods_app(tmp: &std::path::Path) -> (App, Entity, Entity) {
        use bevy::{
            app::{HierarchyPropagatePlugin, PropagateSet},
            camera::{ComputedCameraValues, RenderTargetInfo, visibility::VisibilityPlugin},
            ui::{
                ComputedUiRenderTargetInfo, UiScale, ui_surface::UiSurface,
                update::propagate_ui_target_cameras,
            },
        };
        let launch = MockLaunchHooks::build(vec![(
            "ptr-wasm",
            "Ptr Wasm",
            true,
            BTreeMap::from([
                ("a_bool".into(), mock_key(ConfigValueView::Bool(false), None, None, Some("Enable Flag"), None)),
                ("b_choice".into(), mock_key(ConfigValueView::Text("Low".into()), None, None, None, Some(ConfigWidgetView::Choice(vec!["Low".into(), "Medium".into(), "High".into()])))),
            ]),
        )]);

        let mut state = NativeMcmState::default();
        state.rebuild_mod_list(Some(&launch));
        state.focus = NativeMcmFocus::Options;

        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::input::InputPlugin,
            bevy::asset::AssetPlugin::default(),
            bevy::transform::TransformPlugin,
            bevy::text::TextPlugin,
        ));
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins((
                VisibilityPlugin,
                HierarchyPropagatePlugin::<ComputedUiTargetCamera>::new(PostUpdate),
                HierarchyPropagatePlugin::<ComputedUiRenderTargetInfo>::new(PostUpdate),
                crate::ui_pointer::UiPointerPlugin,
            ))
            .init_resource::<UiScale>()
            .init_resource::<UiSurface>()
            .init_resource::<bevy::ui::UiStack>();
        app.add_systems(
            PostUpdate,
            (ApplyDeferred, propagate_ui_target_cameras, bevy::ui::ui_layout_system).chain(),
        );
        app.configure_sets(
            PostUpdate,
            PropagateSet::<ComputedUiTargetCamera>::default()
                .after(propagate_ui_target_cameras)
                .before(bevy::ui::ui_layout_system),
        );
        app.configure_sets(
            PostUpdate,
            PropagateSet::<ComputedUiRenderTargetInfo>::default()
                .after(propagate_ui_target_cameras)
                .before(bevy::ui::ui_layout_system),
        );
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<SearchKeys>()
        .init_resource::<PauseView>()
        .insert_resource(launch)
        .insert_resource(state)
        .add_systems(Update, native_mods_input_system);

        let camera = app
            .world_mut()
            .spawn((
                Camera2d,
                Camera {
                    computed: ComputedCameraValues {
                        target_info: Some(RenderTargetInfo {
                            physical_size: UVec2::splat(400),
                            scale_factor: 1.0,
                        }),
                        ..default()
                    },
                    ..default()
                },
            ))
            .id();
        let window = app
            .world_mut()
            .spawn((
                bevy::window::Window {
                    resolution: bevy::window::WindowResolution::new(400, 400),
                    ..default()
                },
                bevy::window::PrimaryWindow,
            ))
            .id();
        (app, window, camera)
    }

    fn layout_and_stack(app: &mut App, uinodes: Vec<Entity>) {
        for _ in 0..4 {
            app.update();
        }
        let len = uinodes.len();
        let mut stack = app.world_mut().resource_mut::<bevy::ui::UiStack>();
        stack.uinodes = uinodes;
        stack.partition.clear();
        stack.partition.push(0..len);
    }

    fn wasm_value(app: &App, key: &str) -> String {
        launch_value(app, "ptr-wasm", key)
    }

    #[test]
    fn real_mouse_click_hovers_without_firing_activates_once_and_does_not_double_toggle() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut app, window, camera) = pointer_mods_app(tmp.path());
        let btn_bool = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::OptionRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(20.0),
                    top: px(20.0),
                    width: px(160.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        layout_and_stack(&mut app, vec![btn_bool]);
        assert_eq!(wasm_value(&app, "a_bool"), "false");

        // Moving cursor over button hovers it without toggling.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(60.0, 40.0)));
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Hovered);
        assert_eq!(wasm_value(&app, "a_bool"), "false", "hover must not activate an option");

        // Real left mouse press fires UiPointerPlugin -> PointerState::Pressed -> native_mods_input_system.
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Pressed);
        assert_eq!(wasm_value(&app, "a_bool"), "true", "mouse press must toggle the option");

        // Keeping the mouse held on the next frame must not double-toggle.
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Pressed);
        assert_eq!(wasm_value(&app, "a_bool"), "true", "held mouse must not double-toggle");

        // Release returns to Hovered without re-firing.
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Hovered);
        assert_eq!(wasm_value(&app, "a_bool"), "true");
    }

    #[test]
    fn real_touch_press_activates_native_mods_option() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut app, window, camera) = pointer_mods_app(tmp.path());
        let btn_bool = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::OptionRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(20.0),
                    top: px(80.0),
                    width: px(160.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        layout_and_stack(&mut app, vec![btn_bool]);
        assert_eq!(wasm_value(&app, "a_bool"), "false");

        app.world_mut().write_message(bevy::input::touch::TouchInput {
            window,
            id: 42,
            phase: bevy::input::touch::TouchPhase::Started,
            position: Vec2::new(60.0, 100.0),
            force: None,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_bool).unwrap(), PointerState::Pressed);
        assert_eq!(wasm_value(&app, "a_bool"), "true", "touch press must toggle the option");

        // Held contact must not double-toggle.
        app.update();
        assert_eq!(wasm_value(&app, "a_bool"), "true");
    }

    #[test]
    fn modal_blocks_underlying_clicks_and_ignores_disabled_list_items_while_committing_enabled_pick() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut app, window, camera) = pointer_mods_app(tmp.path());

        // Underlying ModRow and OptionRow buttons laid out behind/beside the modal.
        let btn_mod = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ModRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(10.0),
                    top: px(10.0),
                    width: px(120.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        let btn_opt = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::OptionRow(0),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(150.0),
                    top: px(10.0),
                    width: px(120.0),
                    height: px(40.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        // Blocking modal panel covering btn_opt, plus a disabled and enabled ListPick inside it.
        let modal_panel = app
            .world_mut()
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: px(140.0),
                    top: px(0.0),
                    width: px(220.0),
                    height: px(200.0),
                    ..default()
                },
                bevy::ui::FocusPolicy::Block,
                GlobalZIndex(114),
                UiTargetCamera(camera),
            ))
            .id();
        let pick_disabled = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ListPick(1),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(160.0),
                    top: px(60.0),
                    width: px(160.0),
                    height: px(36.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        let pick_enabled = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ListPick(2),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(160.0),
                    top: px(110.0),
                    width: px(160.0),
                    height: px(36.0),
                    ..default()
                },
                UiTargetCamera(camera),
            ))
            .id();
        layout_and_stack(&mut app, vec![btn_mod, btn_opt, modal_panel, pick_disabled, pick_enabled]);

        // Open ListModal with item 1 disabled and item 2 enabled.
        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.list_draft = Some(ListDraft {
                title: "Choice".into(),
                items: vec![
                    (1, "Low".into(), true),
                    (2, "Medium".into(), false),
                    (3, "High".into(), true),
                ],
                cursor: 0,
                scroll: 0,
                json_target: None,
                codemod_target: Some(("ptr-wasm".into(), "b_choice".into())),
            });
            st.focus = NativeMcmFocus::ListModal;
        }

        // 1. Real click on uncovered underlying ModRow is ignored while modal_open().
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(50.0, 30.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();

        // 2. Real click on modal panel directly over btn_opt is blocked by FocusPolicy::Block.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(180.0, 30.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(*app.world().get::<PointerState>(btn_opt).unwrap(), PointerState::None);
        assert_eq!(wasm_value(&app, "a_bool"), "false");
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();

        // 3. Real click on disabled ListPick(1) does not commit or close the modal.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(200.0, 78.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ListModal);
        assert_eq!(wasm_value(&app, "b_choice"), "Low");
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        app.update();

        // 4. Real click on enabled ListPick(2) commits "High" and closes the modal.
        app.world_mut()
            .get_mut::<bevy::window::Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(200.0, 128.0)));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            window,
            button: MouseButton::Left,
            state: ButtonState::Pressed,
        });
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Options);
        assert!(app.world().resource::<NativeMcmState>().list_draft.is_none());
        assert_eq!(wasm_value(&app, "b_choice"), "High");
    }

    #[test]
    fn all_modal_draw_panels_carry_focus_policy_block() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let cases: Vec<(&str, NativeMcmState)> = vec![
            (
                "scale",
                NativeMcmState {
                    focus: NativeMcmFocus::ScaleModal,
                    scale_draft: Some(ScaleDraft {
                        option_id: 0,
                        title: "Scale".into(),
                        multi: false,
                        scales: 1,
                        active_slider: 0,
                        labels: ["Val".into(), String::new(), String::new()],
                        values: [1.0, 0.0, 0.0],
                        mins: [0.0, 0.0, 0.0],
                        maxs: [10.0, 0.0, 0.0],
                        increments: [1.0, 1.0, 1.0],
                        decimals: [0, 0, 0],
                        suffix: String::new(),
                        json_target: None,
                        codemod_target: None,
                        default_value: None,
                        default_values: None,
                        awaiting_default: false,
                        default_wait_frames: 0,
                        dirty_channels: [false; 3],
                    }),
                    ..default()
                },
            ),
            (
                "list",
                NativeMcmState {
                    focus: NativeMcmFocus::ListModal,
                    list_draft: Some(ListDraft {
                        title: "List".into(),
                        items: vec![(1, "One".into(), true)],
                        cursor: 0,
                        scroll: 0,
                        json_target: None,
                        codemod_target: None,
                    }),
                    ..default()
                },
            ),
            (
                "text",
                NativeMcmState {
                    focus: NativeMcmFocus::TextModal,
                    text_draft: Some(TextDraft {
                        id: "m".into(),
                        key: "k".into(),
                        title: "Text".into(),
                        value: "abc".into(),
                    }),
                    ..default()
                },
            ),
            (
                "keybind",
                NativeMcmState {
                    focus: NativeMcmFocus::KeybindModal,
                    ..default()
                },
            ),
        ];
        for (name, st) in cases {
            let mut world = World::new();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            {
                let mut cmds = Commands::new(&mut queue, &world);
                cmds.spawn(Node::default()).with_children(|root| {
                    draw(root, &look.faces, lb, &st, None, &[], &std::collections::HashMap::new());
                });
            }
            queue.apply(&mut world);
            let mut q = world.query::<(&GlobalZIndex, Option<&bevy::ui::FocusPolicy>)>();
            let panels: Vec<_> = q.iter(&world).filter(|(z, _)| z.0 == 114).collect();
            assert_eq!(panels.len(), 1, "{name} modal must spawn one panel at GlobalZIndex(114)");
            assert_eq!(
                panels[0].1,
                Some(&bevy::ui::FocusPolicy::Block),
                "{name} modal panel must carry FocusPolicy::Block"
            );
        }
    }

    fn rendered_texts(st: &NativeMcmState) -> Vec<String> {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut queue, &world);
            cmds.spawn(Node::default()).with_children(|root| {
                draw(root, &look.faces, lb, st, None, &[], &std::collections::HashMap::new());
            });
        }
        queue.apply(&mut world);
        let mut texts = Vec::new();
        let mut q = world.query::<&Text>();
        for t in q.iter(&world) {
            texts.push(t.0.clone());
        }
        texts
    }

    #[test]
    fn esc_and_backspace_at_mod_list_return_to_pause_main_without_resuming() {
        for key in [KeyCode::Escape, KeyCode::Backspace] {
            let mut app = App::new();
            app.insert_resource(NativeMcmConfig {
                enabled: true,
                data_dir: None,
                config_dir: None,
                allow_home_writes: false,
            })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .insert_resource(ModsEntry(true))
            .init_resource::<NativeMcmState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .init_resource::<PlayClock>()
            .init_resource::<PauseAid>()
            .init_resource::<PauseView>()
            .init_resource::<Settings>()
            .init_resource::<NextState<PlayState>>()
            .insert_resource(State::new(PlayState::Menu))
            .init_resource::<crate::graphics_resume::GraphicsResume>()
            .init_resource::<PageRequest>()
            .init_resource::<LoadList>()
            .init_resource::<PauseStatus>()
            .init_resource::<Listening>()
            .init_resource::<SettingsLayout>()
            .init_resource::<Assets<Image>>()
            .insert_resource(crate::save::SaveConfig::with_dir(None))
            .add_message::<crate::save::SaveRequest>()
            .add_message::<crate::save::LoadRequest>()
            .add_message::<MainMenuRequest>()
            .add_message::<AppExit>()
            .add_message::<crate::ui_sounds::UiSound>()
            .add_systems(Update, (native_mods_input_system, choose, finish_resume).chain());

            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.update();

            assert_eq!(
                *app.world().resource::<Page>(),
                Page::Main,
                "{key:?} at mod list must return to Page::Main"
            );
            assert!(
                app.world().resource::<Paused>().0,
                "{key:?} at mod list must keep pause menu open"
            );
            assert!(
                matches!(
                    app.world().resource::<NextState<PlayState>>(),
                    NextState::Unchanged
                ),
                "{key:?} at mod list must not resume PlayState"
            );
        }
    }

    #[test]
    fn scale_default_reset_works_for_legacy_mcm_json_and_codemod_and_hides_hint_without_default() {
        // 1. Legacy MCM: R requests _DefaultScale, sync updates draft after script replies, Enter commits default.
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], true);
        {
            let g = &mut script.rt.as_mut().unwrap().game;
            McmDriver::open(g);
            g.ui_tree.set("StartMenu/MCM/_ShowScale", fnv_ui::Value::Num(2.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Scale/_Title", fnv_ui::Value::Str("Test Slider".into()));
            g.ui_tree.set("StartMenu/MCM/_Value", fnv_ui::Value::Num(75.0));
            g.ui_tree.set("StartMenu/MCM/_ValueMin", fnv_ui::Value::Num(0.0));
            g.ui_tree.set("StartMenu/MCM/_ValueMax", fnv_ui::Value::Num(100.0));
            g.ui_tree.set("StartMenu/MCM/_ValueIncrement", fnv_ui::Value::Num(5.0));
            g.ui_tree.set("StartMenu/MCM/_ValueDecimal", fnv_ui::Value::Num(0.0));
        }

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: None,
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SearchKeys>()
        .insert_resource(script);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ScaleModal);
        assert_eq!(
            app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            75.0
        );
        assert!(
            rendered_texts(app.world().resource::<NativeMcmState>())
                .iter()
                .any(|t| t.contains("R: Default")),
            "Legacy MCM slider must show R: Default hint"
        );

        // Press R -> requests default from script.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_DefaultScale"), Some(1.0));
        }
        assert!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().awaiting_default);

        // Sync before script responds keeps the draft waiting at 75.0.
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(
            app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            75.0
        );
        assert!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().awaiting_default);

        // Pressing Enter / NumpadEnter / Space while awaiting_default must NOT commit stale 75.0
        // or close the modal / clear _DefaultScale.
        for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.world_mut().run_system_once(native_mods_input_system).unwrap();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            let st = app.world().resource::<NativeMcmState>();
            assert_eq!(st.focus, NativeMcmFocus::ScaleModal, "{key:?} while awaiting default must keep ScaleModal open");
            let draft = st.scale_draft.as_ref().expect("scale_draft must remain open");
            assert_eq!(draft.values[0], 75.0);
            assert!(draft.awaiting_default);
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_DefaultScale"), Some(1.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ShowScale"), Some(2.0));
            assert_ne!(g.ui_tree.get_float("StartMenu/MCM/_NewValue"), Some(1.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Value"), Some(75.0));
        }

        // Script answers: puts default 30.0 in _Value, clears _DefaultScale, keeps _ShowScale = 2.
        {
            let mut st = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut st.rt.as_mut().unwrap().game;
            g.ui_tree.set("StartMenu/MCM/_Value", fnv_ui::Value::Num(30.0));
            g.ui_tree.set("StartMenu/MCM/_DefaultScale", fnv_ui::Value::Num(0.0));
            g.ui_tree.set("StartMenu/MCM/_ShowScale", fnv_ui::Value::Num(2.0));
        }
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let draft = app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap();
            assert_eq!(draft.values[0], 30.0);
            assert!(!draft.awaiting_default);
        }

        // Enter commits the default 30.0 back to MCM.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_Value"), Some(30.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_NewValue"), Some(1.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ShowScale"), Some(0.0));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_DefaultScale"), Some(0.0));
        }

        // 2. JSON slider with explicit default (snapped to min/max/step) and without default.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::write(
            mcm_dir.join("JsonDefaults.json"),
            r#"{
  "modName": "JsonDefaults",
  "displayName": "JSON Defaults",
  "submenus": {
    "0": {
      "listTitle": "Main",
      "options": {
        "0": {
          "title": "With Default",
          "type": 2,
          "scale": { "valueMin": 10, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 },
          "vars": [ { "form": "00000014", "auxVar": "*_JD_With", "key": 0, "default": 52 } ]
        },
        "1": {
          "title": "No Default",
          "type": 2,
          "scale": { "valueMin": 0, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 },
          "vars": [ { "form": "00000014", "auxVar": "*_JD_Without", "key": 0 } ]
        }
      }
    }
  }
}"#,
        )
        .unwrap();

        let base2 = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script2 = make_runtime_from_plugins(&[base2], true);
        {
            let g = &mut script2.rt.as_mut().unwrap().game;
            let e = g.ext.jip.aux.entry(0x14).or_default();
            e.insert("*_jd_with".into(), vec![XVal::Num(80.0)]);
            e.insert("*_jd_without".into(), vec![XVal::Num(40.0)]);
        }

        let mut japp = App::new();
        japp.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SearchKeys>()
        .insert_resource(script2);

        japp.world_mut().run_system_once(sync_native_mcm).unwrap();
        // Open option 0 ("With Default") via pointer click.
        let b0 = japp.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().despawn(b0);
        {
            let st = japp.world().resource::<NativeMcmState>();
            let draft = st.scale_draft.as_ref().unwrap();
            assert_eq!(draft.values[0], 80.0);
            assert!(draft.has_default());
            assert!(
                rendered_texts(st).iter().any(|t| t.contains("R: Default")),
                "JSON slider with explicit default must show R: Default hint"
            );
        }
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            japp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            50.0,
            "JSON default 52 must snap to min=10, step=5 -> 50"
        );
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        {
            let g = &japp.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_jd_with")).and_then(|v| v.first()),
                Some(&XVal::Num(50.0))
            );
        }

        // Open option 1 ("No Default") via pointer click.
        let b1 = japp.world_mut().spawn((Button, NativeMcmButton::OptionRow(1), PointerState::Pressed)).id();
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().despawn(b1);
        {
            let st = japp.world().resource::<NativeMcmState>();
            let draft = st.scale_draft.as_ref().unwrap();
            assert_eq!(draft.values[0], 40.0);
            assert!(!draft.has_default());
            assert!(
                rendered_texts(st).iter().all(|t| !t.contains("R: Default")),
                "JSON slider without explicit default must hide R: Default hint"
            );
        }
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        japp.world_mut().run_system_once(native_mods_input_system).unwrap();
        japp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            japp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            40.0,
            "pressing R on JSON slider without default must leave value unchanged"
        );

        // 3. Code Mod slider: adjusts away from default, R resets to default, Enter saves default.
        let ctmp = tempfile::tempdir().unwrap();
        let launch = MockLaunchHooks::build(vec![(
            "slider-wasm",
            "Slider Wasm",
            true,
            BTreeMap::from([(
                "gain".into(),
                mock_key(
                    ConfigValueView::Int(50),
                    Some(ConfigValueView::Int(10)),
                    Some(ConfigValueView::Int(100)),
                    None,
                    Some(ConfigWidgetView::Slider { step: 5.0, decimals: 0, suffix: None }),
                ),
            )]),
        )]);

        let mut st = NativeMcmState::default();
        st.rebuild_mod_list(Some(&launch));
        st.focus = NativeMcmFocus::Options;

        let mut capp = App::new();
        capp.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(ctmp.path().to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .insert_resource(ButtonInput::<KeyCode>::default())
        .init_resource::<SearchKeys>()
        .init_resource::<PauseView>()
        .insert_resource(launch)
        .insert_resource(st);

        let cb = capp.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().despawn(cb);
        assert!(
            rendered_texts(capp.world().resource::<NativeMcmState>())
                .iter()
                .any(|t| t.contains("R: Default")),
            "Code Mod slider must show R: Default hint"
        );
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            capp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            55.0
        );
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(
            capp.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0],
            50.0
        );
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        capp.world_mut().run_system_once(native_mods_input_system).unwrap();
        capp.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
        assert_eq!(launch_value(&capp, "slider-wasm", "gain"), "50");
    }

    #[test]
    fn rebuild_mod_list_excludes_non_configurable_codemods() {
        let launch = MockLaunchHooks::build(vec![
            ("disabled-mod", "Disabled", false, BTreeMap::from([("val".into(), mock_key(ConfigValueView::Int(1), None, None, None, None))])),
            ("no-config-perm", "No Perm", false, BTreeMap::from([("val".into(), mock_key(ConfigValueView::Int(1), None, None, None, None))])),
            ("empty-schema", "Empty", true, BTreeMap::new()),
            ("enabled-cfg", "Enabled", true, BTreeMap::from([("val".into(), mock_key(ConfigValueView::Int(1), None, None, None, None))])),
        ]);

        let mut st = NativeMcmState::default();
        st.rebuild_mod_list(Some(&launch));
        let ids: Vec<&str> = st
            .mods
            .iter()
            .filter_map(|m| match m {
                ModSource::CodeMod { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["enabled-cfg"]);
    }

    #[test]
    fn native_mcm_modals_are_opaque_and_scale_modal_fits_r_default_hint() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let scale = ScaleDraft {
            option_id: 0,
            title: "Visibility Distance".into(),
            multi: false,
            scales: 1,
            active_slider: 0,
            labels: ["Visibility Distance".into(), String::new(), String::new()],
            values: [25.0, 0.0, 0.0],
            mins: [5.0, 0.0, 0.0],
            maxs: [100.0, 0.0, 0.0],
            increments: [1.0, 1.0, 1.0],
            decimals: [0, 0, 0],
            suffix: "m".into(),
            json_target: None,
            codemod_target: Some(CodeModScaleTarget {
                id: "m".into(),
                key: "k".into(),
                is_int: true,
            }),
            default_value: Some(25.0),
            default_values: None,
            awaiting_default: false,
            default_wait_frames: 0,
            dirty_channels: [false; 3],
        };
        let list = ListDraft {
            title: "Style".into(),
            items: vec![(0, "Default".into(), true)],
            cursor: 0,
            scroll: 0,
            json_target: Some((0, 0, 0)),
            codemod_target: None,
        };
        let text = TextDraft {
            id: "m".into(),
            key: "k".into(),
            title: "Name".into(),
            value: "hello".into(),
        };

        let check_modal = |name: &str,
                           draw_fn: &dyn Fn(&mut ChildSpawnerCommands)|
         -> Node {
            let mut world = World::new();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            {
                let mut cmds = Commands::new(&mut queue, &world);
                cmds.spawn(Node::default()).with_children(|r| draw_fn(r));
            }
            queue.apply(&mut world);
            let mut q = world.query::<(
                &Node,
                &BackgroundColor,
                &GlobalZIndex,
                Option<&bevy::ui::FocusPolicy>,
            )>();
            let modals: Vec<_> = q
                .iter(&world)
                .filter(|(_, _, z, _)| z.0 == 114)
                .map(|(n, bg, _, fp)| (n.clone(), *bg, fp.copied()))
                .collect();
            assert_eq!(modals.len(), 1, "{name} must spawn exactly one GlobalZIndex(114) modal panel");
            let (node, bg, fp) = &modals[0];
            assert_eq!(bg.0.alpha(), 1.0, "{name} modal background must be 100% opaque");
            assert_eq!(bg.0, Color::BLACK, "{name} modal background must be Color::BLACK");
            assert_eq!(
                *fp,
                Some(bevy::ui::FocusPolicy::Block),
                "{name} modal panel must carry FocusPolicy::Block"
            );
            node.clone()
        };

        let scale_node = check_modal("scale", &|r| draw_scale_modal(r, &look.faces, lb, &scale));
        let _ = check_modal("list", &|r| draw_list_modal(r, &look.faces, lb, &list));
        let _ = check_modal("text", &|r| draw_text_modal(r, &look.faces, lb, &text));
        let _ = check_modal("keybind", &|r| draw_keybind_modal(r, &look.faces, lb));

        let scale_width = match scale_node.width {
            Val::Px(px) => px,
            Val::Vh(vh) => vh * page_h() / 100.0,
            other => panic!("expected Px or Vh width on scale modal, got {other:?}"),
        };
        let hint_w = look
            .faces
            .small
            .font
            .width("Left/Right: Adjust   Enter: Accept   R: Default   Esc: Cancel");
        assert!(
            scale_width >= hint_w + 36.0 - 0.01,
            "scale modal width {scale_width} must contain R: Default hint ({hint_w}) + 36px padding"
        );
    }

    #[test]
    fn draw_list_modal_fits_long_option_label() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let modal_width = lb.width.min(480.0);
        let max_label_w = (modal_width - 48.0).max(1.0);
        let long_label = "Extremely long option label ".repeat(6);
        assert!(long_label.len() > 100);
        assert!(look.faces.entry.font.width(&long_label) > max_label_w);

        let list = ListDraft {
            title: "Style".into(),
            items: vec![(0, long_label.clone(), true)],
            cursor: 0,
            scroll: 0,
            json_target: Some((0, 0, 0)),
            codemod_target: None,
        };

        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut queue, &world);
            cmds.spawn(Node::default()).with_children(|r| {
                draw_list_modal(r, &look.faces, lb, &list);
            });
        }
        queue.apply(&mut world);

        let mut q = world.query::<&Text>();
        let texts: Vec<String> = q.iter(&world).map(|t| t.0.clone()).collect();
        let rendered = texts
            .iter()
            .find(|t| *t != "Style")
            .expect("list modal must render the option label text");
        let rendered_w = look.faces.entry.font.width(rendered);
        assert!(
            rendered.len() < long_label.len(),
            "long list option label must be truncated, got {rendered:?}"
        );
        assert!(
            rendered.ends_with('…') || rendered.ends_with("..."),
            "truncated list option label must end with ellipsis, got {rendered:?}"
        );
        assert!(
            rendered_w <= max_label_w + 0.01,
            "rendered label width {rendered_w} must fit within {max_label_w}"
        );
    }

    #[test]
    fn native_mcm_graphical_sliders_color_picker_json_actions_2col_search_and_mouse_keybinds() {
        // 1. JSON mod exercising MultiScale (type 8), Color (type 9), Action (type 6),
        //    Text cycling (type 7), Keybind (type 3), enable==2 greyed row, 2-column layout,
        //    and Defaults reset.
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::write(
            mcm_dir.join("AdvancedMod.json"),
            r#"{
  "modName": "AdvancedMod",
  "displayName": "Advanced Suite",
  "saveFile": "AdvancedMod.ini",
  "submenus": {
    "0": {
      "listTitle": "Controls",
      "columns": 2,
      "enable": 1,
      "options": {
        "0": {
          "title": "Action Trigger",
          "type": 6,
          "enable": 1,
          "vars": [ { "form": "00000014", "auxVar": "*_Adv_Act", "key": 0 } ]
        },
        "1": {
          "title": "XYZ Offsets",
          "type": 8,
          "enable": 1,
          "strings": ["X", "Y", "Z"],
          "scales": [
            { "valueMin": 0, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 },
            { "valueMin": 0, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 },
            { "valueMin": 0, "valueMax": 100, "valueIncrement": 5, "valueDecimal": 0 }
          ],
          "vars": [
            { "form": "00000014", "auxVar": "*_Adv_XYZ", "key": 0, "default": 20 },
            { "form": "00000014", "auxVar": "*_Adv_XYZ", "key": 1, "default": 40 },
            { "form": "00000014", "auxVar": "*_Adv_XYZ", "key": 2, "default": 60 }
          ]
        },
        "2": {
          "title": "HUD Accent",
          "type": 9,
          "enable": 1,
          "vars": [
            { "form": "00000014", "auxVar": "*_Adv_RGB", "key": 0, "default": 255 },
            { "form": "00000014", "auxVar": "*_Adv_RGB", "key": 1, "default": 182 },
            { "form": "00000014", "auxVar": "*_Adv_RGB", "key": 2, "default": 66 }
          ]
        },
        "3": {
          "title": "Mode Cycle",
          "type": 7,
          "enable": 1,
          "strings": ["Normal", "Compact"],
          "vars": [ { "form": "00000014", "auxVar": "*_Adv_Mode", "key": 0, "default": 0 } ]
        },
        "4": {
          "title": "Mouse Hotkey",
          "type": 3,
          "enable": 1,
          "vars": [ { "form": "00000014", "auxVar": "*_Adv_Key", "key": 0, "default": 18 } ]
        },
        "5": {
          "title": "Locked Option",
          "type": 5,
          "enable": 2,
          "vars": [ { "form": "00000014", "auxVar": "*_Adv_Lock", "key": 0, "default": 0 } ]
        }
      }
    }
  }
}"#,
        )
        .unwrap();

        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let script = make_runtime_from_plugins(&[base], true);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseScroll>()
        .init_resource::<SearchKeys>()
        .insert_resource(script);

        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(app.world().resource::<NativeMcmState>().active_columns(), 2);

        // 2-column navigation: focus Options, ArrowRight moves 0 -> 1, ArrowLeft moves 1 -> 0, ArrowLeft again -> ModRail.
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::Options;
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().selected_option, 1);

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowLeft);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().selected_option, 0);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Options);

        // Option 0 (JSON Action, type 6): activating writes 1.0.
        let b_act = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(0), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_act);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_act")).and_then(|v| v.first()),
                Some(&XVal::Num(1.0))
            );
        }

        // Option 1 (JSON MultiScale, type 8): click opens ScaleModal with 3 channels; drag channel 1 track to 75% (75.0) and accept via ModalAccept.
        let b_ms = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(1), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_ms);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ScaleModal);
        assert_eq!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().scales, 3);

        let track1 = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ScaleTrack(1),
                PointerState::Pressed,
                RelativeCursorPosition { cursor_over: true, normalized: Some(Vec2::new(0.25, 0.0)) },
            ))
            .id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(track1);
        assert_eq!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[1], 75.0);

        let accept_ms = app.world_mut().spawn((Button, NativeMcmButton::ModalAccept, PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(accept_ms);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_xyz")),
                Some(&vec![XVal::Num(20.0), XVal::Num(75.0), XVal::Num(60.0)])
            );
        }

        // Option 2 (JSON Color, type 9): click opens ColorModal; pick preset 4 ("Red": [255, 64, 64]) and adjust blue channel via ColorTrack, then ModalAccept.
        let b_col = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(2), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_col);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ColorModal);

        let preset = app.world_mut().spawn((Button, NativeMcmButton::ColorPreset(4), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(preset);
        assert_eq!(app.world().resource::<NativeMcmState>().color_draft.as_ref().unwrap().rgb, [255, 64, 64]);

        let ctrack = app
            .world_mut()
            .spawn((
                Button,
                NativeMcmButton::ColorTrack(2),
                PointerState::Pressed,
                RelativeCursorPosition { cursor_over: true, normalized: Some(Vec2::new(0.5, 0.0)) },
            ))
            .id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(ctrack);
        assert_eq!(app.world().resource::<NativeMcmState>().color_draft.as_ref().unwrap().rgb, [255, 64, 255]);

        let accept_col = app.world_mut().spawn((Button, NativeMcmButton::ModalAccept, PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(accept_col);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_rgb")),
                Some(&vec![XVal::Num(255.0), XVal::Num(64.0), XVal::Num(255.0)])
            );
        }

        // Option 3 (JSON Text, type 7 with 2 strings): clicking cycles 0 -> 1.
        let b_txt = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(3), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_txt);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_mode")).and_then(|v| v.first()),
                Some(&XVal::Num(1.0))
            );
        }

        // Option 4 (JSON Keybind, type 3): captures MouseButton::Right -> DX 257 and formats nicely.
        let b_key = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(4), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_key);
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::KeybindModal);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Right);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Options);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_key")).and_then(|v| v.first()),
                Some(&XVal::Num(257.0))
            );
        }
        assert_eq!(format_dx_key(0x12), "E");
        assert_eq!(format_dx_key(257), "Mouse2");

        // Option 5 (enable == 2 greyed): clicking does NOT write anything.
        let b_dis = app.world_mut().spawn((Button, NativeMcmButton::OptionRow(5), PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_dis);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert!(g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_lock")).is_none());
        }

        // Click [Defaults] button -> resets MultiScale, Color, Mode, and Keybind back to JSON defaults.
        let b_def = app.world_mut().spawn((Button, NativeMcmButton::Defaults, PointerState::Pressed)).id();
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().despawn(b_def);
        {
            let g = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_xyz")),
                Some(&vec![XVal::Num(20.0), XVal::Num(40.0), XVal::Num(60.0)])
            );
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_rgb")),
                Some(&vec![XVal::Num(255.0), XVal::Num(182.0), XVal::Num(66.0)])
            );
            assert_eq!(
                g.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_adv_key")).and_then(|v| v.first()),
                Some(&XVal::Num(18.0))
            );
        }

        // Live mod search: press `/` -> Search focus -> type filter -> Esc clears & returns to ModRail.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Slash);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Search);
        app.world_mut().resource_mut::<SearchKeys>().0 = vec![SearchKey::Text("Adv".into())];
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<SearchKeys>().0.clear();
        assert_eq!(app.world().resource::<NativeMcmState>().search, "Adv");
        assert_eq!(app.world().resource::<NativeMcmState>().filtered_mod_indices().len(), 1);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().search, "");
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ModRail);

        // Draw ColorModal and verify preset swatches and 3 RGB tracks spawn cleanly.
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let col = ColorDraft {
            option_id: 0,
            title: "HUD Accent".into(),
            rgb: [255, 182, 66],
            initial_rgb: [255, 182, 66],
            active_channel: 0,
            default_rgb: Some([Some(255), Some(182), Some(66)]),
            json_target: Some((0, 0, 2)),
            awaiting_init: false,
            init_wait_frames: 0,
            user_edited: false,
            awaiting_default: false,
            default_wait_frames: 0,
            dirty_channels: [false; 3],
        };
        let mut draw_world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut queue, &draw_world);
            cmds.spawn(Node::default()).with_children(|r| {
                draw_color_modal(r, &look.faces, lb, &col);
            });
        }
        queue.apply(&mut draw_world);
        let mut btn_q = draw_world.query::<&NativeMcmButton>();
        let btns: Vec<NativeMcmButton> = btn_q.iter(&draw_world).copied().collect();
        assert_eq!(btns.iter().filter(|b| matches!(b, NativeMcmButton::ColorPreset(_))).count(), 12);
        assert_eq!(btns.iter().filter(|b| matches!(b, NativeMcmButton::ColorTrack(_))).count(), 3);
        assert!(btns.contains(&NativeMcmButton::ModalAccept));
        assert!(btns.contains(&NativeMcmButton::ModalDefault));
        assert!(btns.contains(&NativeMcmButton::ModalCancel));

        // Scrollable submenu tabs: 10 submenus with active_tab = 9 renders tab #10 (index 9).
        let ten_titles: Vec<String> = (1..=10).map(|i| format!("Submenu {i}")).collect();
        let mut tab_world = World::new();
        let mut tab_queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut tab_queue, &tab_world);
            cmds.spawn(Node::default()).with_children(|r| {
                draw_submenu_tabs(r, &look.faces, -250.0, 72.0, 580.0, &ten_titles, 9);
            });
        }
        tab_queue.apply(&mut tab_world);
        let mut tab_q = tab_world.query::<&NativeMcmButton>();
        let tab_btns: Vec<NativeMcmButton> = tab_q.iter(&tab_world).copied().collect();
        assert!(
            tab_btns.contains(&NativeMcmButton::SubMenuTab(9)),
            "10th submenu tab must be rendered when selected; got {tab_btns:?}"
        );
    }

    fn make_runtime_and_sim(plugins: &[Plugin], native_mcm: bool) -> (ScriptState, SimState) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let lo = LoadOrder::new(plugins).unwrap();
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let forms: &'static FormStore = Box::leak(Box::new(FormStore::build(&lo, &schema)));
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::build(&lo, &schema)));
        let data: &'static ScriptGameData = Box::leak(Box::new(ScriptGameData::build(
            &lo,
            &schema,
            FunctionTable::load(&functions).unwrap(),
            &json,
            refs,
        )));
        let mut sim = SimState { forms, refs, world: SimWorld::new(forms, refs, SimConfig::default()) };
        let mut state = ScriptState::over_no_plugins();
        state.rt = None;
        let rt = state.init_runtime_with_native_mcm(data, &mut sim, false, None, false, native_mcm);
        state.rt = Some(rt);
        (state, sim)
    }

    #[test]
    fn played_world_lending_reads_and_writes_sim_state_not_standin_world() {
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let glob = record(
            b"GLOB",
            0x0900,
            &[
                sub(b"EDID", z("LiveWorldFlag")),
                sub(b"FNAM", vec![b'f']),
                sub(b"FLTV", 0.0f32.to_le_bytes().to_vec()),
            ],
        );
        let plug = Plugin::parse(&[tes4(), top(b"GLOB", &glob)].concat(), "LiveWorld.esp".into()).unwrap();
        let (mut script, mut sim) = make_runtime_and_sim(&[base, plug], true);
        let glob_id = FormId(0x0100_0900);

        // Give SimState (played world) and rt.game.world (stand-in) distinct values!
        sim.world.set_global(glob_id, 1.0).unwrap();
        script.rt.as_mut().unwrap().game.world.set_global(glob_id, 999.0).unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::write(
            mcm_dir.join("LiveWorld.json"),
            r#"{
                "modName": "LiveWorld",
                "displayName": "Live World Mod",
                "submenus": {
                    "0": {
                        "listTitle": "Main",
                        "options": {
                            "1": {
                                "title": "Played Flag",
                                "type": 5,
                                "enable": 1,
                                "vars": [ { "global": "LiveWorldFlag", "default": 0 } ]
                            }
                        }
                    }
                }
            }"#,
        )
        .unwrap();

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: None,
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SearchKeys>()
        .insert_resource(script)
        .insert_resource(sim);

        // Sync reads from SimState.world (1.0), NOT from stand-in world (999.0).
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        assert_eq!(app.world().resource::<NativeMcmState>().active_json_values, vec![(0, 1.0)]);

        // Enter options and toggle via native_mods_input_system -> updates SimState.world to 0.0,
        // leaving stand-in rt.game.world untouched at 999.0.
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::Options;
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();

        assert_eq!(app.world().resource::<SimState>().world.global(glob_id).unwrap(), 0.0);
        assert_eq!(
            app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.world.global(glob_id).unwrap(),
            999.0
        );
    }

    #[test]
    fn production_collect_search_keys_drives_native_search_and_text_modal() {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<SearchKeys>()
            .init_resource::<crate::bindings::KeyboardCapture>()
            .init_resource::<NativeMcmState>()
            .add_systems(Update, (super::collect_search_keys, native_mods_input_system).chain());

        // Frame 1 (Focus = Search): real KeyboardInput messages flow through the persistent
        // production schedule (collect_search_keys -> native_mods_input_system).
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::Search;
        {
            let mut w = app.world_mut().resource_mut::<Messages<KeyboardInput>>();
            w.write(aid_key(KeyCode::KeyF, Key::Character("F".into()), Some("F")));
            w.write(aid_key(KeyCode::KeyO, Key::Character("o".into()), Some("o")));
            w.write(aid_key(KeyCode::KeyX, Key::Character("x".into()), Some("x")));
            w.write(aid_key(KeyCode::Backspace, Key::Backspace, None));
            w.write(aid_key(KeyCode::KeyV, Key::Character("v".into()), Some("v")));
        }
        app.update();
        assert!(app.world().resource::<crate::bindings::KeyboardCapture>().0);
        assert_eq!(app.world().resource::<NativeMcmState>().search, "Fov");

        // Frame 2 (Focus = TextModal): persistent MessageReader cursor does NOT replay frame 1's
        // keys; only '!' arrives and appends cleanly to TextDraft.
        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.focus = NativeMcmFocus::TextModal;
            st.text_draft = Some(TextDraft { id: "m".into(), key: "k".into(), title: "Title".into(), value: "Hi".into() });
        }
        {
            let mut w = app.world_mut().resource_mut::<Messages<KeyboardInput>>();
            w.write(aid_key(KeyCode::Digit1, Key::Character("!".into()), Some("!")));
        }
        app.update();
        assert!(app.world().resource::<crate::bindings::KeyboardCapture>().0);
        assert_eq!(app.world().resource::<NativeMcmState>().text_draft.as_ref().unwrap().value, "Hi!");

        // Frame 3 (Focus = ModRail): KeyboardCapture returns to false.
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::ModRail;
        app.update();
        assert!(!app.world().resource::<crate::bindings::KeyboardCapture>().0);
    }

    #[test]
    fn continuous_mouse_drag_clamping_release_and_wheel_keybind_capture() {
        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<SearchKeys>()
            .init_resource::<NativeMcmState>()
            .add_systems(Update, native_mods_input_system);

        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.focus = NativeMcmFocus::ScaleModal;
            st.scale_draft = ScaleDraft::try_from_json(
                "FOV",
                "",
                &McmJsonScale { min: 0.0, max: 100.0, increment: 1.0, decimals: 0 },
                10.0,
                (0, 0, 0),
            );
        }
        let track = app
            .world_mut()
            .spawn((
                NativeMcmButton::ScaleTrack(0),
                PointerState::Pressed,
                RelativeCursorPosition { cursor_over: true, normalized: Some(Vec2::new(0.0, 0.0)) },
            ))
            .id();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);

        // Frame 1: initial press sets 50% (x = 0.0 -> frac = 0.5 -> 50.0) and starts dragging_slider.
        app.update();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        assert_eq!(app.world().resource::<NativeMcmState>().dragging_slider, Some(0));
        assert_eq!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0], 50.0);

        // Frame 2: pointer held & dragged out-of-track right (x = 0.9 -> frac = 1.4 -> clamped to 100.0)
        // WITHOUT PointerState changing again (persistent schedule preserves Changed<PointerState>).
        app.world_mut().entity_mut(track).get_mut::<RelativeCursorPosition>().unwrap().normalized = Some(Vec2::new(0.9, 0.0));
        app.update();
        assert_eq!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0], 100.0);

        // Frame 3: mouse released & PointerState transitions to Hovered -> dragging ends and further
        // cursor movement does NOT alter value.
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
        *app.world_mut().entity_mut(track).get_mut::<PointerState>().unwrap() = PointerState::Hovered;
        app.world_mut().entity_mut(track).get_mut::<RelativeCursorPosition>().unwrap().normalized = Some(Vec2::new(-0.4, 0.0));
        app.update();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        assert_eq!(app.world().resource::<NativeMcmState>().dragging_slider, None);
        assert_eq!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().values[0], 100.0);

        // Despawn track before entering KeybindModal wheel capture scenario.
        app.world_mut().entity_mut(track).despawn();
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], true);
        McmDriver::open(&mut script.rt.as_mut().unwrap().game);
        app.insert_resource(script);
        app.world_mut().resource_mut::<NativeMcmState>().scale_draft = None;
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::KeybindModal;
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta = Vec2::new(0.0, 1.0);
        app.update();
        assert_eq!(
            app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/_Value"),
            Some(264.0)
        );
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::KeybindModal;
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta = Vec2::new(0.0, -1.0);
        app.update();
        assert_eq!(
            app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/_Value"),
            Some(265.0)
        );
    }

    #[test]
    fn viewport_scrolling_29_options_sparse_legacy_columns_14_mod_rail_and_session_search_reset() {
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };

        // 1. 29-option 2-column JSON submenu: selecting index 28 makes OptionRow(28) visible.
        let mut st = NativeMcmState::default();
        let opts: Vec<McmJsonOption> = (1..=29)
            .map(|id| McmJsonOption {
                id,
                title: format!("Opt {id}"),
                mouse: String::new(),
                kind: McmOptionType::Toggle,
                enabled: true,
                visible_disabled: false,
                indent: 0,
                suffix: String::new(),
                scale: None,
                scales: vec![],
                strings: vec![],
                vars: vec![],
                call: None,
            })
            .collect();
        st.json_mods.push(McmJsonMod {
            mod_name: "Many".into(),
            display_name: "Many Opts".into(),
            description: String::new(),
            save_file: None,
            requirements: vec![],
            submenus: vec![fnv_game::mcm_json::McmJsonSubmenu {
                id: 0,
                list_title: "Main".into(),
                page_title: "Many".into(),
                columns: 2,
                enabled: true,
                options: opts,
            }],
        });
        st.rebuild_mod_list(None);
        st.focus = NativeMcmFocus::Options;
        st.selected_option = 28;
        st.clamp_option_cursor(None);
        assert_eq!(st.option_scroll, 2);

        let mut world = World::new();
        let mut q = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut q, &world);
            cmds.spawn(Node::default()).with_children(|root| {
                draw(root, &look.faces, lb, &st, None, &[], &std::collections::HashMap::new());
            });
        }
        q.apply(&mut world);
        let drawn_btns: Vec<NativeMcmButton> = world.query::<&NativeMcmButton>().iter(&world).copied().collect();
        assert!(drawn_btns.contains(&NativeMcmButton::OptionRow(28)), "29th option must render inside viewport");

        // 2. Sparse legacy 2-column options (Option1 left, Option4 right) keep odd/even columns.
        let mut leg = NativeMcmState::default();
        leg.legacy_snapshot.columns = 2;
        leg.legacy_snapshot.mods.push(LegacyMcmMod {
            form: FormId(0x0100_0A00),
            name: "Sparse".into(),
            mod_index: 1,
            mod_index2: 0,
        });
        leg.legacy_snapshot.options = vec![
            fnv_game::mcm_driver::McmOptionRow {
                id: 1,
                title: "Left1".into(),
                kind: McmOptionType::Toggle,
                enabled: true,
                visible_disabled: false,
                value_text: String::new(),
                value_num: 1.0,
                indent: 0,
                highlight: false,
                prefix: String::new(),
                text_on: "ON".into(),
                text_off: "OFF".into(),
                suffix: String::new(),
                rgb: None,
                color_values: None,
                image: None,
            },
            fnv_game::mcm_driver::McmOptionRow {
                id: 4,
                title: "Right4".into(),
                kind: McmOptionType::Toggle,
                enabled: true,
                visible_disabled: false,
                value_text: String::new(),
                value_num: 0.0,
                indent: 0,
                highlight: false,
                prefix: String::new(),
                text_on: "ON".into(),
                text_off: "OFF".into(),
                suffix: String::new(),
                rgb: None,
                color_values: None,
                image: None,
            },
        ];
        leg.rebuild_mod_list(None);
        let mut lworld = World::new();
        let mut lq = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut lq, &lworld);
            cmds.spawn(Node::default()).with_children(|root| {
                draw(root, &look.faces, lb, &leg, None, &[], &std::collections::HashMap::new());
            });
        }
        lq.apply(&mut lworld);
        let mut row_pos = std::collections::HashMap::new();
        for (btn, node) in lworld.query::<(&NativeMcmButton, &Node)>().iter(&lworld) {
            if let NativeMcmButton::OptionRow(idx) = *btn {
                // `from_middle(x, y, ..)` keeps `node.left == Percent(50%)` and places the
                // column offset `x` in `node.margin.left`.
                row_pos.insert(idx, (node.margin.left, node.top));
            }
        }
        let (left0, top0) = row_pos.get(&0).copied().expect("Option1 (odd) must render");
        let (left1, top1) = row_pos.get(&1).copied().expect("Option4 (even) must render");
        assert_ne!(left0, left1, "Option1 (odd) and Option4 (even) must render in different columns");
        assert_ne!(top0, top1, "Option1 (row 0) and Option4 (row 1) must render on different rows");

        // 3. 14-mod rail: selecting mod 13 scrolls against rail_visible_rows() (13) so ModRow(13) draws.
        let mut rail_st = NativeMcmState::default();
        for i in 0..14 {
            rail_st.json_mods.push(McmJsonMod {
                mod_name: format!("Mod{i:02}"),
                display_name: format!("Mod {i:02}"),
                description: String::new(),
                save_file: None,
                requirements: vec![],
                submenus: vec![],
            });
        }
        rail_st.rebuild_mod_list(None);
        select_mod_at(&mut rail_st, 13, None);
        assert_eq!(rail_st.mod_scroll, 1);
        let mut rworld = World::new();
        let mut rq = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut rq, &rworld);
            cmds.spawn(Node::default()).with_children(|root| {
                draw(root, &look.faces, lb, &rail_st, None, &[], &std::collections::HashMap::new());
            });
        }
        rq.apply(&mut rworld);
        let rail_btns: Vec<NativeMcmButton> = rworld.query::<&NativeMcmButton>().iter(&rworld).copied().collect();
        assert!(rail_btns.contains(&NativeMcmButton::ModRow(13)), "14th mod must render inside rail viewport");

        // 4. Session reset clears search filter.
        rail_st.search = "Mod 13".into();
        rail_st.reset_for_session_change();
        assert!(rail_st.search.is_empty());
    }

    #[test]
    fn legacy_color_delayed_init_default_timeout_hover_zero_and_native_image_nodes() {
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut script = make_runtime_from_plugins(&[base], true);
        {
            let g = &mut script.rt.as_mut().unwrap().game;
            McmDriver::open(g);
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_enable", fnv_ui::Value::Num(1.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_type", fnv_ui::Value::Num(9.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_title", fnv_ui::Value::Str("Accent".into()));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_value1", fnv_ui::Value::Num(10.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_value2", fnv_ui::Value::Num(20.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_value3", fnv_ui::Value::Num(30.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option2/_enable", fnv_ui::Value::Num(2.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option2/_type", fnv_ui::Value::Num(5.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option2/_title", fnv_ui::Value::Str("Greyed".into()));
            g.ui_tree.update_values();
        }

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ModsEntry>()
            .init_resource::<LegacyModsAvailable>()
            .init_resource::<NativeMcmState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<SearchKeys>()
            .insert_resource(script);

        // Pointer-only hover onto legacy _enable == 2 option publishes _optionID = 0 without keyboard input.
        let hover_row = app
            .world_mut()
            .spawn((NativeMcmButton::OptionRow(1), PointerState::None))
            .id();
        let initial_snap = McmDriver::snapshot(&app.world().resource::<ScriptState>().rt.as_ref().unwrap().game);
        {
            let mut st = app.world_mut().resource_mut::<NativeMcmState>();
            st.mods = vec![ModSource::LegacyMcm { mod_index: 1, mod_index2: 0, name: "L".into() }];
            st.legacy_snapshot = initial_snap;
            st.focus = NativeMcmFocus::Options;
            st.selected_option = 0;
        }
        {
            let mut sc = app.world_mut().resource_mut::<ScriptState>();
            McmDriver::hover_option(&mut sc.rt.as_mut().unwrap().game, 1);
        }
        *app.world_mut().entity_mut(hover_row).get_mut::<PointerState>().unwrap() = PointerState::Hovered;
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        assert_eq!(
            app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/MCM_Options/_optionID"),
            Some(0.0),
            "pointer hover onto _enable == 2 row must publish _optionID = 0"
        );
        app.world_mut().entity_mut(hover_row).despawn();

        // Open Option 1 color modal -> awaiting_init = true. Even after > LEGACY_COLOR_INIT_WAIT_MAX_FRAMES
        // (unlocking can_accept()), a slower script response on frame 6 STILL reconciles untouched RGB!
        McmDriver::activate_option(&mut app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game, 1);
        for _ in 0..=LEGACY_COLOR_INIT_WAIT_MAX_FRAMES + 1 {
            app.world_mut().run_system_once(sync_native_mcm).unwrap();
        }
        {
            let d = app.world().resource::<NativeMcmState>().color_draft.as_ref().unwrap();
            assert!(d.awaiting_init);
            assert!(d.can_accept(), "direct-edit mod must be allowed to accept after wait window");
        }
        {
            let mut sc = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut sc.rt.as_mut().unwrap().game;
            g.ui_tree.set("StartMenu/MCM/_Value1", fnv_ui::Value::Num(44.0));
            g.ui_tree.set("StartMenu/MCM/_Value2", fnv_ui::Value::Num(88.0));
            g.ui_tree.set("StartMenu/MCM/_Value3", fnv_ui::Value::Num(132.0));
            g.ui_tree.set("StartMenu/MCM/_ShowScale", fnv_ui::Value::Num(2.0));
            g.ui_tree.update_values();
        }
        app.world_mut().run_system_once(sync_native_mcm).unwrap();
        {
            let d = app.world().resource::<NativeMcmState>().color_draft.as_ref().unwrap();
            assert_eq!(d.rgb, [44, 88, 132], "delayed script response after frame 4 must still reconcile");
            assert!(!d.awaiting_init);
            assert!(d.can_accept());
        }

        // Request Default (KeyR) AND simulate script hiding MCM_RGB while _DefaultScale stays pending ->
        // timeout advances independently of snapshot presence, clears _DefaultScale, and closes orphaned draft.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        app.world_mut().run_system_once(native_mods_input_system).unwrap();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert!(app.world().resource::<NativeMcmState>().color_draft.as_ref().unwrap().awaiting_default);
        {
            let mut sc = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut sc.rt.as_mut().unwrap().game;
            g.ui_tree.set("StartMenu/MCM/MCM_RGB/visible", fnv_ui::Value::Num(0.0));
            g.ui_tree.set("StartMenu/MCM/_ShowScale", fnv_ui::Value::Num(0.0));
            g.ui_tree.update_values();
        }
        for _ in 0..LEGACY_DEFAULT_WAIT_MAX_FRAMES {
            app.world_mut().run_system_once(sync_native_mcm).unwrap();
        }
        assert!(app.world().resource::<NativeMcmState>().color_draft.is_none());
        assert_eq!(
            app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/_DefaultScale"),
            Some(0.0)
        );

        // Single enabled legacy submenu produces 2 tabs (0 Main + 1 Submenu), disabled submenu
        // is excluded, and switching updates _ActiveSubMenu cleanly.
        let mut sub_st = NativeMcmState {
            mods: vec![ModSource::LegacyMcm { mod_index: 3, mod_index2: 0, name: "SoloSub".into() }],
            ..Default::default()
        };
        sub_st.legacy_snapshot.sub_menus = vec![
            fnv_game::mcm_driver::McmSubMenu {
                id: 1,
                title: "Hidden Disabled".into(),
                enabled: false,
            },
            fnv_game::mcm_driver::McmSubMenu {
                id: 2,
                title: "Extra".into(),
                enabled: true,
            },
        ];
        assert_eq!(
            legacy_submenu_tabs(&sub_st),
            vec![(0, "SoloSub".into()), (2, "Extra".into())]
        );
        {
            let mut sc = app.world_mut().resource_mut::<ScriptState>();
            let g = &mut sc.rt.as_mut().unwrap().game;
            select_submenu_at(&mut sub_st, 1, Some(g));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ActiveSubMenu"), Some(2.0));
            select_submenu_at(&mut sub_st, 0, Some(g));
            assert_eq!(g.ui_tree.get_float("StartMenu/MCM/_ActiveSubMenu"), Some(0.0));
        }

        // Interface picture resolution through Pictures::picture against a real synthetic VFS
        // containing `textures\interface\art\icon.dds` (uncompressed 1x1 32-bit TGA).
        let vfs_tmp = tempfile::tempdir().unwrap();
        let art_dir = vfs_tmp.path().join("textures").join("interface").join("art");
        std::fs::create_dir_all(&art_dir).unwrap();
        let tga_1x1: [u8; 22] = [
            0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 0x20, 255, 182, 66, 255,
        ];
        std::fs::write(art_dir.join("icon.dds"), tga_1x1).unwrap();
        let schema_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif");
        let game_data = nvf_assets::GameData::open(vfs_tmp.path(), &schema_dir).expect("synthetic VFS GameData");
        let mut images = Assets::<Image>::default();
        let mut pics = crate::interface::Pictures::load(Some(&game_data));
        let resolved_icon = pics
            .picture(&normalize_interface_picture_path(r"interface\art\icon.dds"), Some(&game_data), &mut images, false)
            .expect("XML texture-relative path must resolve from textures\\interface\\art\\icon.dds");
        assert!(images.get(&resolved_icon.0).is_some());
        assert_eq!(
            pics.locate(&normalize_interface_picture_path(r"textures\interface\art\banner.dds"), None, &|_| None).texture,
            r"textures\interface\art\banner.dds"
        );

        // Legacy _type == 6 renders custom _textOff/_textOn labels (not numeric "0"/"1") and
        // native option & banner images spawn real Bevy ImageNodes when Pictures resolve.
        let look = PauseLook::plain();
        let lb = ListBox { left: -560.0, width: 920.0 };
        let mut img_st = NativeMcmState {
            mods: vec![ModSource::LegacyMcm { mod_index: 1, mod_index2: 0, name: "ArtMod".into() }],
            ..Default::default()
        };
        img_st.legacy_snapshot.banner_image = Some("interface\\art\\banner.dds".into());
        img_st.legacy_snapshot.options = vec![
            fnv_game::mcm_driver::McmOptionRow {
                id: 1,
                title: "Icon Option".into(),
                kind: McmOptionType::Action,
                enabled: true,
                visible_disabled: false,
                value_text: "0".into(),
                value_num: 0.0,
                indent: 0,
                highlight: false,
                prefix: String::new(),
                text_on: "Enabled Label".into(),
                text_off: "Disabled Label".into(),
                suffix: String::new(),
                rgb: None,
                color_values: None,
                image: Some("interface\\art\\icon.dds".into()),
            },
            fnv_game::mcm_driver::McmOptionRow {
                id: 2,
                title: "Icon Option On".into(),
                kind: McmOptionType::Action,
                enabled: true,
                visible_disabled: false,
                value_text: "1".into(),
                value_num: 1.0,
                indent: 0,
                highlight: false,
                prefix: String::new(),
                text_on: "Enabled Label".into(),
                text_off: "Disabled Label".into(),
                suffix: String::new(),
                rgb: None,
                color_values: None,
                image: None,
            },
        ];
        let mut tex_map = std::collections::HashMap::new();
        tex_map.insert(
            normalize_interface_picture_path("interface\\art\\banner.dds"),
            (Handle::<Image>::default(), None),
        );
        tex_map.insert(
            normalize_interface_picture_path("interface\\art\\icon.dds"),
            (Handle::<Image>::default(), None),
        );
        let mut draw_world = World::new();
        let mut dq = bevy::ecs::world::CommandQueue::default();
        {
            let mut cmds = Commands::new(&mut dq, &draw_world);
            cmds.spawn(Node::default()).with_children(|root| {
                draw(root, &look.faces, lb, &img_st, None, &[], &tex_map);
            });
        }
        dq.apply(&mut draw_world);
        let img_count = draw_world.query::<&ImageNode>().iter(&draw_world).count();
        assert_eq!(img_count, 2, "both banner_image and opt.image must spawn native ImageNodes");
        let drawn_texts: Vec<String> = draw_world.query::<&Text>().iter(&draw_world).map(|t| t.0.clone()).collect();
        assert!(drawn_texts.iter().any(|t| t == "Disabled Label"), "legacy _type==6 val 0 must render text_off; got {drawn_texts:?}");
        assert!(drawn_texts.iter().any(|t| t == "Enabled Label"), "legacy _type==6 val 1 must render text_on; got {drawn_texts:?}");
    }

    #[test]
    fn xml_draw_filter_gates_on_native_mcm_and_preserves_mcm_images() {
        let mut ui = fnv_ui::Ui::new();
        let xml = r#"<menu name="StartMenu"><class>&StartMenu;</class><rect name="NOGLOW_BRANCH"><rect name="main_container"></rect></rect></menu>"#;
        let src = MemSource::default().with("menus\\options\\start_menu.xml", xml);
        let menu = ui.load_menu(&src, "menus\\options\\start_menu.xml").unwrap();
        fnv_ui::mcm_virtual::ensure_virtual_mcm(&mut ui).unwrap();
        // Inject a visible custom image under StartMenu/MCM/MCM_Images (post-mount injection)
        // and make a virtual chrome child visible too so we verify the filter's exact boundary.
        ui.set("StartMenu/MCM/visible", fnv_ui::Value::Num(1.0));
        ui.set("StartMenu/MCM/MCM_Images/visible", fnv_ui::Value::Num(1.0));
        let inject_src = MemSource::default()
            .with(
                "menus\\mod_poster.xml",
                r#"<image name="ModPoster"><visible>1</visible><x>20</x><y>20</y><width>120</width><height>80</height><filename>interface\mod\poster.dds</filename></image>"#,
            )
            .with(
                "menus\\chrome_bg.xml",
                r#"<rect name="MCM_Back"><visible>1</visible><width>100</width><height>100</height><image name="bg"><visible>1</visible><width>100</width><height>100</height><filename>interface\mcm\bg.dds</filename></image></rect>"#,
            );
        assert!(ui.inject_file(&inject_src, "StartMenu/MCM/MCM_Images", "menus\\mod_poster.xml"));
        assert!(ui.inject_file(&inject_src, "StartMenu/MCM", "menus\\chrome_bg.xml"));
        ui.update_values();

        let measured = |_: f64, _: &str, _: Option<f64>| (0.0, 0.0);
        let resolve = |_: f64| 1u8;
        let (raw_pieces, _) = crate::tiles::draw::pieces_with_fonts(
            &ui,
            menu,
            &measured,
            &resolve,
            crate::tiles::draw::Select::Mods { vanilla: None, by_locus: true },
            true,
        );
        assert!(raw_pieces.len() >= 2, "expected both ModPoster and chrome bg pieces before filtering");

        // When native_mcm == false, filter_mods_page_pieces must NOT strip virtual chrome.
        let mut unfiltered = raw_pieces.clone();
        crate::tiles::draw::filter_mods_page_pieces(&ui, false, &mut unfiltered);
        assert_eq!(unfiltered.len(), raw_pieces.len());

        // When native_mcm == true, virtual chrome is removed while custom MCM_Images/ModPoster stays!
        let mut filtered = raw_pieces;
        crate::tiles::draw::filter_mods_page_pieces(&ui, true, &mut filtered);
        let kept_names: Vec<&str> = filtered.iter().map(|p| ui.tile(p.tile).name.as_str()).collect();
        assert!(kept_names.contains(&"ModPoster"), "custom MCM_Images tile must survive draw filter; got {kept_names:?}");
        assert!(!kept_names.contains(&"bg"), "virtual MCM chrome must be suppressed; got {kept_names:?}");
    }

    #[test]
    fn modal_partial_multiscale_reset_failed_write_retention_and_redraw_stable_hover() {
        let base = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let (mut script, sim) = make_runtime_and_sim(&[base], true);
        let tmp = tempfile::tempdir().unwrap();
        let mcm_dir = tmp.path().join("MCM");
        let cfg_dir = tmp.path().join("Config");
        std::fs::create_dir_all(&mcm_dir).unwrap();
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            mcm_dir.join("ModalPartial.json"),
            r#"{
                "modName": "ModalPartial",
                "displayName": "Modal Partial",
                "saveFile": "ModalPartial.ini",
                "submenus": {
                    "0": {
                        "listTitle": "Main",
                        "options": {
                            "1": {
                                "title": "Partial Multi",
                                "type": 8,
                                "scales": [
                                    { "valueMin": 0, "valueMax": 10, "valueIncrement": 1, "valueDecimal": 0 },
                                    { "valueMin": 0, "valueMax": 10, "valueIncrement": 5, "valueDecimal": 0 }
                                ],
                                "vars": [
                                    { "form": "00000014", "auxVar": "*_MP_MS", "key": 0, "configINI": "MS:Ch0", "default": 2 },
                                    { "form": "00000014", "auxVar": "*_MP_MS", "key": 1, "configINI": "MS:Ch1" }
                                ]
                            },
                            "2": {
                                "title": "Missing Trait Slider",
                                "type": 2,
                                "scale": { "valueMin": 0, "valueMax": 10, "valueIncrement": 1, "valueDecimal": 0 },
                                "vars": [ { "uiTrait": "StartMenu/DoesNotExist/_x" } ]
                            },
                            "3": {
                                "title": "Missing Trait List",
                                "type": 1,
                                "strings": ["One", "Two"],
                                "vars": [ { "uiTrait": "StartMenu/DoesNotExist/_y" } ]
                            },
                            "4": {
                                "title": "Missing Trait Key",
                                "type": 3,
                                "vars": [ { "uiTrait": "StartMenu/DoesNotExist/_z" } ]
                            }
                        }
                    }
                }
            }"#,
        )
        .unwrap();
        // Seed channel 1 to unnormalized 7.0 on step-5 scale.
        script
            .rt
            .as_mut()
            .unwrap()
            .game
            .ext
            .jip
            .aux
            .entry(0x14)
            .or_default()
            .insert("*_mp_ms".into(), vec![XVal::Num(9.0), XVal::Num(7.0)]);

        let mut app = App::new();
        app.insert_resource(NativeMcmConfig {
            enabled: true,
            data_dir: Some(tmp.path().to_path_buf()),
            config_dir: Some(cfg_dir.clone()),
            allow_home_writes: false,
        })
        .insert_resource(Paused(true))
        .insert_resource(Page::Mods)
        .init_resource::<ModsEntry>()
        .init_resource::<LegacyModsAvailable>()
        .init_resource::<NativeMcmState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SearchKeys>()
        .insert_resource(script)
        .insert_resource(sim)
        .add_systems(Update, (sync_native_mcm, native_mods_input_system).chain());

        app.update();
        // 1. Open Partial MultiScale modal -> press R (resets ONLY channel 0) -> press Enter.
        app.world_mut().resource_mut::<NativeMcmState>().focus = NativeMcmFocus::Options;
        app.world_mut().resource_mut::<NativeMcmState>().selected_option = 0;
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::ScaleModal);

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().scale_draft.as_ref().unwrap().dirty_channels, [true, false, false]);

        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Options);
        assert_eq!(
            app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ext.jip.aux.get(&0x14).and_then(|m| m.get("*_mp_ms")),
            Some(&vec![XVal::Num(2.0), XVal::Num(7.0)]),
            "modal R+Accept must preserve untouched channel 1 at 7.0"
        );
        let ini_text = std::fs::read_to_string(cfg_dir.join("ModalPartial.ini")).unwrap_or_default();
        assert!(ini_text.contains("Ch0=2"));
        assert!(!ini_text.contains("Ch1"));

        // 2. Failed JSON writes on Scale, List, and Keybind retain their modal + set status_message.
        for (opt_idx, expected_focus) in [
            (1usize, NativeMcmFocus::ScaleModal),
            (2usize, NativeMcmFocus::ListModal),
            (3usize, NativeMcmFocus::KeybindModal),
        ] {
            app.world_mut().resource_mut::<NativeMcmState>().selected_option = opt_idx;
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            assert_eq!(app.world().resource::<NativeMcmState>().focus, expected_focus);

            let commit_key = if expected_focus == NativeMcmFocus::KeybindModal { KeyCode::KeyG } else { KeyCode::Enter };
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(commit_key);
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            assert_eq!(
                app.world().resource::<NativeMcmState>().focus,
                expected_focus,
                "failed write on option {opt_idx} must keep modal open"
            );
            assert!(app.world().resource::<NativeMcmState>().status_message.is_some());

            // Esc cancels cleanly.
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
            assert_eq!(app.world().resource::<NativeMcmState>().focus, NativeMcmFocus::Options);
        }

        // 3. Persistent schedule hover lifecycle across overlay redraws + horizontal keyboard nav + leave.
        let mut h_app = App::new();
        let base2 = Plugin::parse(&tes4(), "FalloutNV.esm".into()).unwrap();
        let mut h_script = make_runtime_from_plugins(&[base2], true);
        {
            let g = &mut h_script.rt.as_mut().unwrap().game;
            McmDriver::open(g);
            g.ui_tree.set("StartMenu/MCM/MCM_Options/_columns", fnv_ui::Value::Num(2.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_enable", fnv_ui::Value::Num(1.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_type", fnv_ui::Value::Num(4.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option1/_title", fnv_ui::Value::Str("Left1".into()));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option2/_enable", fnv_ui::Value::Num(1.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option2/_type", fnv_ui::Value::Num(4.0));
            g.ui_tree.set("StartMenu/MCM/MCM_Options/Option2/_title", fnv_ui::Value::Str("Right2".into()));
            g.ui_tree.update_values();
        }
        let h_snap = McmDriver::snapshot(&h_script.rt.as_ref().unwrap().game);
        h_app
            .insert_resource(NativeMcmConfig { enabled: true, data_dir: None, config_dir: None, allow_home_writes: false })
            .insert_resource(Paused(true))
            .insert_resource(Page::Mods)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<SearchKeys>()
            .insert_resource(NativeMcmState {
                mods: vec![ModSource::LegacyMcm { mod_index: 1, mod_index2: 0, name: "L".into() }],
                legacy_snapshot: h_snap,
                focus: NativeMcmFocus::Options,
                selected_option: 0,
                ..default()
            })
            .insert_resource(h_script)
            .add_systems(Update, native_mods_input_system);

        // Pointer hovers OptionRow(0) -> publishes _optionID = 1.
        let r0 = h_app.world_mut().spawn((NativeMcmButton::OptionRow(0), PointerState::Hovered)).id();
        h_app.update();
        assert_eq!(
            h_app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/MCM_Options/_optionID"),
            Some(1.0)
        );
        // Horizontal ArrowRight selects OptionRow(1) (id = 2) -> publishes _optionID = 2;
        // redrawing a fresh OptionRow(0) under the stationary pointer does NOT overwrite _optionID = 2!
        h_app.world_mut().entity_mut(r0).despawn();
        let r0_redrawn = h_app.world_mut().spawn((NativeMcmButton::OptionRow(0), PointerState::Hovered)).id();
        h_app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
        h_app.update();
        h_app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert_eq!(
            h_app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/MCM_Options/_optionID"),
            Some(2.0),
            "horizontal ArrowRight must publish id=2 and stationary pointer redraw must not clobber it"
        );
        // Pointer leaves all option rows -> publishes _optionID = 0.
        *h_app.world_mut().entity_mut(r0_redrawn).get_mut::<PointerState>().unwrap() = PointerState::None;
        h_app.update();
        assert_eq!(
            h_app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree.get_float("StartMenu/MCM/MCM_Options/_optionID"),
            Some(0.0),
            "leaving all option rows with pointer must clear _optionID to 0"
        );
    }

    #[test]
    fn native_mcm_settings_row_persists_to_ui_section_and_keeps_live_config_until_restart() {
        let dir = std::env::temp_dir().join(format!("nvf-native-mcm-setting-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("NVForever.ini");

        let mut app = App::new();
        app.insert_resource(SettingsFile(Some(ini_path.clone())))
            .insert_resource(NativeMcmConfig::default())
            .init_resource::<NativeMcmSetting>();
        crate::settings::add_setting(
            &mut app,
            crate::settings::Setting {
                key: SETTING_KEY,
                group: super::GROUP_MENUS,
                label: "Native MCM",
                note: "On: NVForever's own Mods page for MCM, JSON and code mod settings. Off: MCM's menu and scripts. Takes effect at the next start.",
                switches: "",
                get: |w| w.resource::<NativeMcmSetting>().0,
                set: |w, on| w.resource_mut::<NativeMcmSetting>().0 = on,
                slider: None,
            },
        );
        crate::settings::set_applies_at_start(&mut app, SETTING_KEY);

        assert!(!app.world().resource::<NativeMcmSetting>().0);
        assert!(!app.world().resource::<NativeMcmConfig>().enabled);
        let idx = app.world().resource::<crate::settings::Settings>().index(SETTING_KEY).unwrap();
        assert!(app.world().resource::<crate::settings::Settings>().applies_at_start(SETTING_KEY));

        // Flip ON: writes [UI] NativeMCM=1, never [Settings] native-mcm, and leaves live config off.
        assert_eq!(crate::settings::flip(app.world_mut(), idx), Some(true));
        assert!(app.world().resource::<NativeMcmSetting>().0);
        assert!(!app.world().resource::<NativeMcmConfig>().enabled);
        let ini = std::fs::read_to_string(&ini_path).unwrap();
        assert_eq!(fnv_install::ini_get(&ini, INI_SECTION, INI_KEY).as_deref(), Some("1"), "{ini}");
        assert_eq!(fnv_install::ini_get(&ini, crate::settings::SECTION, SETTING_KEY), None, "{ini}");
        assert!(NativeMcmConfig::from_run(None, &SettingsFile(Some(ini_path.clone()))).enabled);

        // Reload in a fresh app: apply_stored restores NativeMcmSetting from [UI] NativeMCM.
        let mut reloaded = App::new();
        reloaded
            .insert_resource(SettingsFile(Some(ini_path.clone())))
            .init_resource::<NativeMcmSetting>();
        crate::settings::add_setting(
            &mut reloaded,
            crate::settings::Setting {
                key: SETTING_KEY,
                group: super::GROUP_MENUS,
                label: "Native MCM",
                note: "On: NVForever's own Mods page for MCM, JSON and code mod settings. Off: MCM's menu and scripts. Takes effect at the next start.",
                switches: "",
                get: |w| w.resource::<NativeMcmSetting>().0,
                set: |w, on| w.resource_mut::<NativeMcmSetting>().0 = on,
                slider: None,
            },
        );
        crate::settings::apply_stored(reloaded.world_mut());
        assert!(reloaded.world().resource::<NativeMcmSetting>().0);

        // Flip OFF: writes [UI] NativeMCM=0.
        let idx2 = reloaded.world().resource::<crate::settings::Settings>().index(SETTING_KEY).unwrap();
        assert_eq!(crate::settings::flip(reloaded.world_mut(), idx2), Some(false));
        let ini_off = std::fs::read_to_string(&ini_path).unwrap();
        assert_eq!(fnv_install::ini_get(&ini_off, INI_SECTION, INI_KEY).as_deref(), Some("0"), "{ini_off}");
        assert!(!NativeMcmConfig::from_run(None, &SettingsFile(Some(ini_path))).enabled);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
