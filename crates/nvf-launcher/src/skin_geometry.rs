//! Pure geometry, JSON schema, layout metrics, and memory/disk budget planning for
//! Phase 4 stylized launcher skins (`docs/design/launcher-custom-themes.md`, #6949).
//!
//! Everything in this module is `[design]`: no value or behaviour is read from the games.
//! It has no dependency on `app.rs`, `custom_theme.rs`, or `theme_picture.rs` so it can
//! be tested and reviewed independently of Phase 3.

use eframe::egui::{pos2, vec2, Rect, Vec2};
use serde_json::{Map, Number, Value};
use std::collections::BTreeSet;

/// Current `skin.format` version written by this launcher (`[design]`).
pub const SKIN_FORMAT: u64 = 1;
/// Maximum character length for optional `skin.author`, matching `custom_theme::MAX_AUTHOR` (`[design]`).
pub const MAX_SKIN_AUTHOR: usize = 60;

/// Recognised `skin.icons.<key>` names matching the launcher's navigation pages and links (`[design]`).
pub const ICON_KEYS: [&str; 9] = [
    "home",
    "settings",
    "mods",
    "code_mods",
    "game",
    "coop",
    "benchmark",
    "website",
    "github",
];

/// Minimum height (in points) reserved for the content interior inside `content_margin` (`[design]`).
pub const MIN_CONTENT_HEIGHT: f32 = 300.0;
/// Minimum width (in points) reserved for the content interior inside `content_margin` (`[design]`).
pub const MIN_CONTENT_WIDTH: f32 = 500.0;
/// Fixed width (in points) of the launcher's left side bar (`[design]`).
pub const SIDE_BAR_WIDTH: f32 = 210.0;
/// Window-size snap step (in points) used when resolving layout metrics so window drags do not flap (`[design]`).
pub const SNAP_STEP: f32 = 8.0;

/// Maximum number of tiles emitted along any single tiled edge or strip axis (`[design]`).
pub const MAX_TILES_PER_EDGE: usize = 64;

/// Maximum decoded GPU texture memory for one theme's skin parts: 64 MiB (`[design]`).
pub const SKIN_TEXTURE_BUDGET: u64 = 64 * 1024 * 1024;
/// Maximum total on-disk size of referenced picture files in one theme folder: 200 MiB (`[design]`).
pub const SKIN_DISK_CAP: u64 = 200 * 1024 * 1024;

// Metric clamp ranges and defaults (`[design]`).
const TOP_BAR_HEIGHT_MIN: f32 = 60.0;
const TOP_BAR_HEIGHT_MAX: f32 = 120.0;
const TOP_BAR_HEIGHT_DEFAULT: f32 = 60.0;

const TOP_BAR_PADDING_MIN: f32 = 4.0;
const TOP_BAR_PADDING_MAX: f32 = 24.0;
const TOP_BAR_PADDING_DEFAULT: f32 = 8.0;

const CONTENT_MARGIN_MIN: f32 = 8.0;
const CONTENT_MARGIN_MAX: f32 = 48.0;
const CONTENT_MARGIN_DEFAULT: f32 = 16.0;

const CARD_MARGIN_MIN: f32 = 8.0;
const CARD_MARGIN_MAX: f32 = 32.0;
const CARD_MARGIN_DEFAULT: f32 = 16.0;

const SIDE_BAR_MARGIN_MIN: f32 = 8.0;
const SIDE_BAR_MARGIN_MAX: f32 = 32.0;
const SIDE_BAR_MARGIN_DEFAULT: f32 = 12.0;

const BOTTOM_BAR_HEIGHT_MIN: f32 = 48.0;
const BOTTOM_BAR_HEIGHT_MAX: f32 = 160.0;
const BOTTOM_BAR_HEIGHT_DEFAULT: f32 = 56.0;

const BOTTOM_BAR_PADDING_MIN: f32 = 4.0;
const BOTTOM_BAR_PADDING_MAX: f32 = 24.0;
const BOTTOM_BAR_PADDING_DEFAULT: f32 = 4.0;

const WARNING_PADDING_MIN: f32 = 4.0;
const WARNING_PADDING_MAX: f32 = 16.0;

// ---------------------------------------------------------------------------
// Schema enums
// ---------------------------------------------------------------------------

/// How nine-slice edges fill the span between corners (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeMode {
    #[default]
    Stretch,
    Tile,
}

impl EdgeMode {
    pub const ALL: [EdgeMode; 2] = [EdgeMode::Stretch, EdgeMode::Tile];

    pub fn key(self) -> &'static str {
        match self {
            EdgeMode::Stretch => "stretch",
            EdgeMode::Tile => "tile",
        }
    }

    pub fn from_key(key: &str) -> Option<EdgeMode> {
        match key {
            "stretch" => Some(EdgeMode::Stretch),
            "tile" => Some(EdgeMode::Tile),
            _ => None,
        }
    }
}

/// How picture bars and strips fit inside their destination rect (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StripFit {
    Cover,
    Stretch,
    #[default]
    Contain,
    Tile,
}

impl StripFit {
    pub const ALL: [StripFit; 4] = [
        StripFit::Cover,
        StripFit::Stretch,
        StripFit::Contain,
        StripFit::Tile,
    ];

    pub fn key(self) -> &'static str {
        match self {
            StripFit::Cover => "cover",
            StripFit::Stretch => "stretch",
            StripFit::Contain => "contain",
            StripFit::Tile => "tile",
        }
    }

    pub fn from_key(key: &str) -> Option<StripFit> {
        match key {
            "cover" => Some(StripFit::Cover),
            "stretch" => Some(StripFit::Stretch),
            "contain" => Some(StripFit::Contain),
            "tile" => Some(StripFit::Tile),
            _ => None,
        }
    }
}

/// Corner anchor for `skin.content_decoration` (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl Anchor {
    pub const ALL: [Anchor; 4] = [
        Anchor::TopLeft,
        Anchor::TopRight,
        Anchor::BottomLeft,
        Anchor::BottomRight,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top_left",
            Anchor::TopRight => "top_right",
            Anchor::BottomLeft => "bottom_left",
            Anchor::BottomRight => "bottom_right",
        }
    }

    pub fn from_key(key: &str) -> Option<Anchor> {
        match key {
            "top_left" => Some(Anchor::TopLeft),
            "top_right" => Some(Anchor::TopRight),
            "bottom_left" => Some(Anchor::BottomLeft),
            "bottom_right" => Some(Anchor::BottomRight),
            _ => None,
        }
    }
}

/// Kind of skin part, determining its maximum texture side cap (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartKind {
    TopBar,
    SideBar,
    BottomBar,
    TopBarCentre,
    BottomBarStrip,
    MessageFrame,
    ContentFrame,
    ContentDecoration,
    CardFrame,
    TextBoxFrame,
    MainButton,
    Button,
    PageButton,
    Icon,
    SelectedMarker,
    HeadingOrnament,
    WarningPlate,
}

/// Nested visual state for button skin parts (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ButtonState {
    Normal,
    Hovered,
    Pressed,
    Disabled,
    Selected,
}

impl ButtonState {
    pub const ALL: [ButtonState; 5] = [
        ButtonState::Normal,
        ButtonState::Hovered,
        ButtonState::Pressed,
        ButtonState::Disabled,
        ButtonState::Selected,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ButtonState::Normal => "normal",
            ButtonState::Hovered => "hovered",
            ButtonState::Pressed => "pressed",
            ButtonState::Disabled => "disabled",
            ButtonState::Selected => "selected",
        }
    }

    pub fn from_key(key: &str) -> Option<ButtonState> {
        match key {
            "normal" => Some(ButtonState::Normal),
            "hovered" => Some(ButtonState::Hovered),
            "pressed" => Some(ButtonState::Pressed),
            "disabled" => Some(ButtonState::Disabled),
            "selected" => Some(ButtonState::Selected),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Nine-slice insets & quads
// ---------------------------------------------------------------------------

/// Nine-slice insets in upright source-image pixels `[left, top, right, bottom]` (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Insets {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Insets {
    pub const ZERO: Insets = Insets {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    pub const fn new(left: u32, top: u32, right: u32, bottom: u32) -> Insets {
        Insets {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Scales the upright source insets by the decoder's per-axis shrink factor `(shrink_x, shrink_y)`,
    /// returning `[left, top, right, bottom]` in decoded texture pixels.
    /// Non-finite or negative shrink factors clamp to `0.0`.
    pub fn scale_for_shrink(&self, shrink_x: f32, shrink_y: f32) -> [f32; 4] {
        let sx = if shrink_x.is_finite() && shrink_x > 0.0 {
            shrink_x
        } else {
            0.0
        };
        let sy = if shrink_y.is_finite() && shrink_y > 0.0 {
            shrink_y
        } else {
            0.0
        };
        [
            self.left as f32 * sx,
            self.top as f32 * sy,
            self.right as f32 * sx,
            self.bottom as f32 * sy,
        ]
    }
}

/// One textured quad produced by [`nine_slice`] or [`tiles`] (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceQuad {
    /// Destination rectangle in egui points (boundaries snapped to physical pixels).
    pub rect: Rect,
    /// Normalized texture coordinates in `[0.0, 1.0]`.
    pub uv: Rect,
}

// ---------------------------------------------------------------------------
// Schema wrappers (preserving unknown keys/values on JSON round-trip)
// ---------------------------------------------------------------------------

/// One `skin.<part>` JSON object, preserving unknown keys and values on round-trip (`[design]`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SkinPart(pub Map<String, Value>);

impl SkinPart {
    /// Creates a minimal part referencing `file` in the theme's folder.
    pub fn new(file: &str, copied: bool) -> SkinPart {
        let mut m = Map::new();
        m.insert("file".into(), Value::String(file.to_string()));
        m.insert("copied".into(), Value::Bool(copied));
        SkinPart(m)
    }

    /// The `file` string, as written.
    pub fn file(&self) -> Option<&str> {
        self.0.get("file").and_then(Value::as_str)
    }

    pub fn set_file(&mut self, file: &str) {
        self.0.insert("file".into(), Value::String(file.to_string()));
    }

    /// Nine-slice insets `[left, top, right, bottom]` as whole numbers `>= 0`.
    /// Missing or malformed entries read as [`Insets::ZERO`].
    pub fn insets(&self) -> Insets {
        let Some(arr) = self.0.get("insets").and_then(Value::as_array) else {
            return Insets::ZERO;
        };
        if arr.len() != 4 {
            return Insets::ZERO;
        }
        let mut out = [0_u32; 4];
        for (dst, val) in out.iter_mut().zip(arr.iter()) {
            let Some(n) = val.as_u64() else {
                return Insets::ZERO;
            };
            *dst = u32::try_from(n).unwrap_or(u32::MAX);
        }
        Insets::new(out[0], out[1], out[2], out[3])
    }

    pub fn set_insets(&mut self, insets: Insets) {
        self.0.insert(
            "insets".into(),
            Value::Array(vec![
                Value::from(insets.left),
                Value::from(insets.top),
                Value::from(insets.right),
                Value::from(insets.bottom),
            ]),
        );
    }

    /// Nine-slice edge mode; defaults to [`EdgeMode::Stretch`] for missing or unknown values.
    pub fn edge(&self) -> EdgeMode {
        self.0
            .get("edge")
            .and_then(Value::as_str)
            .and_then(EdgeMode::from_key)
            .unwrap_or_default()
    }

    pub fn set_edge(&mut self, edge: EdgeMode) {
        self.0.insert("edge".into(), Value::String(edge.key().into()));
    }

    /// Picture/strip fit mode; defaults to [`StripFit::Contain`] for missing or unknown values.
    pub fn fit(&self) -> StripFit {
        self.0
            .get("fit")
            .and_then(Value::as_str)
            .and_then(StripFit::from_key)
            .unwrap_or_default()
    }

    pub fn set_fit(&mut self, fit: StripFit) {
        self.0.insert("fit".into(), Value::String(fit.key().into()));
    }

    /// Picture density (`1` or `2`). Unknown values read as `1` while staying untouched in the map.
    pub fn density(&self) -> u8 {
        match self.0.get("density").and_then(Value::as_u64) {
            Some(2) => 2,
            _ => 1,
        }
    }

    pub fn set_density(&mut self, density: u8) {
        let clamped = if density == 2 { 2 } else { 1 };
        self.0.insert("density".into(), Value::from(clamped));
    }

    /// Corner anchor for `content_decoration`; defaults to [`Anchor::BottomRight`].
    pub fn anchor(&self) -> Anchor {
        self.0
            .get("anchor")
            .and_then(Value::as_str)
            .and_then(Anchor::from_key)
            .unwrap_or_default()
    }

    pub fn set_anchor(&mut self, anchor: Anchor) {
        self.0
            .insert("anchor".into(), Value::String(anchor.key().into()));
    }

    /// Whether the launcher copied this file into the theme folder: only `true` counts.
    pub fn copied(&self) -> bool {
        self.0.get("copied") == Some(&Value::Bool(true))
    }

    pub fn set_copied(&mut self, copied: bool) {
        self.0.insert("copied".into(), Value::Bool(copied));
    }
}

/// Optional layout metrics under `skin.metrics` (in points) (`[design]`).
///
/// Unspecified (`None`) fields use the launcher's default values when resolved.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SkinMetrics {
    pub top_bar_height: Option<f32>,
    pub top_bar_padding: Option<f32>,
    pub content_margin: Option<f32>,
    pub card_margin: Option<f32>,
    pub side_bar_margin: Option<f32>,
    pub bottom_bar_height: Option<f32>,
    pub bottom_bar_padding: Option<f32>,
    pub warning_padding: Option<f32>,
}

/// Clamped and window-scaled layout metrics ready for one frame (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedMetrics {
    pub top_bar_height: f32,
    pub top_bar_padding: f32,
    pub content_margin: f32,
    pub card_margin: f32,
    pub side_bar_margin: f32,
    pub bottom_bar_height: f32,
    pub bottom_bar_padding: f32,
    pub warning_padding: f32,
    /// Window size snapped down to [`SNAP_STEP`] increments.
    pub snapped_window: Vec2,
    /// Resulting content interior size inside `content_margin`.
    pub content_size: Vec2,
    /// `true` if even all minimum metrics could not meet [`MIN_CONTENT_WIDTH`] and [`MIN_CONTENT_HEIGHT`].
    pub floored: bool,
}

impl SkinMetrics {
    /// Returns a `SkinMetrics` with every field set to its maximum clamp value.
    pub const fn max_all() -> SkinMetrics {
        SkinMetrics {
            top_bar_height: Some(TOP_BAR_HEIGHT_MAX),
            top_bar_padding: Some(TOP_BAR_PADDING_MAX),
            content_margin: Some(CONTENT_MARGIN_MAX),
            card_margin: Some(CARD_MARGIN_MAX),
            side_bar_margin: Some(SIDE_BAR_MARGIN_MAX),
            bottom_bar_height: Some(BOTTOM_BAR_HEIGHT_MAX),
            bottom_bar_padding: Some(BOTTOM_BAR_PADDING_MAX),
            warning_padding: Some(WARNING_PADDING_MAX),
        }
    }

    /// Reads `SkinMetrics` from a JSON object map, ignoring non-numeric or non-finite values.
    pub fn from_map(map: &Map<String, Value>) -> SkinMetrics {
        let get = |k: &str| {
            map.get(k)
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .filter(|v| v.is_finite())
        };
        SkinMetrics {
            top_bar_height: get("top_bar_height"),
            top_bar_padding: get("top_bar_padding"),
            content_margin: get("content_margin"),
            card_margin: get("card_margin"),
            side_bar_margin: get("side_bar_margin"),
            bottom_bar_height: get("bottom_bar_height"),
            bottom_bar_padding: get("bottom_bar_padding"),
            warning_padding: get("warning_padding"),
        }
    }

    /// Writes `SkinMetrics` into a JSON object map, preserving any unknown keys in `existing`.
    pub fn to_map(&self, existing: Option<&Map<String, Value>>) -> Map<String, Value> {
        let mut out = existing.cloned().unwrap_or_default();
        let fields: [(&str, Option<f32>); 8] = [
            ("top_bar_height", self.top_bar_height),
            ("top_bar_padding", self.top_bar_padding),
            ("content_margin", self.content_margin),
            ("card_margin", self.card_margin),
            ("side_bar_margin", self.side_bar_margin),
            ("bottom_bar_height", self.bottom_bar_height),
            ("bottom_bar_padding", self.bottom_bar_padding),
            ("warning_padding", self.warning_padding),
        ];
        for (k, val) in fields {
            match val.and_then(|v| {
                if v.is_finite() {
                    Number::from_f64(f64::from(v)).map(Value::Number)
                } else {
                    None
                }
            }) {
                Some(v) => {
                    out.insert(k.into(), v);
                }
                None => {
                    out.remove(k);
                }
            }
        }
        out
    }

    /// Snaps `window_size` down to [`SNAP_STEP`] (8 px) increments, clamps every metric to its
    /// allowed range, and steps metrics down in table order toward their minimums until the
    /// content interior inside `content_margin` is at least [`MIN_CONTENT_WIDTH`] x [`MIN_CONTENT_HEIGHT`].
    ///
    /// When `has_warning_plate` is `false`, `warning_padding` is always `0.0`.
    pub fn resolve_for_window(&self, window_size: Vec2, has_warning_plate: bool) -> ResolvedMetrics {
        let snapped_w = snap_down(window_size.x);
        let snapped_h = snap_down(window_size.y);

        let mut top_bar_height = clamp_or(
            self.top_bar_height,
            TOP_BAR_HEIGHT_DEFAULT,
            TOP_BAR_HEIGHT_MIN,
            TOP_BAR_HEIGHT_MAX,
        );
        let top_bar_padding = clamp_or(
            self.top_bar_padding,
            TOP_BAR_PADDING_DEFAULT,
            TOP_BAR_PADDING_MIN,
            TOP_BAR_PADDING_MAX,
        );
        let mut content_margin = clamp_or(
            self.content_margin,
            CONTENT_MARGIN_DEFAULT,
            CONTENT_MARGIN_MIN,
            CONTENT_MARGIN_MAX,
        );
        let card_margin = clamp_or(
            self.card_margin,
            CARD_MARGIN_DEFAULT,
            CARD_MARGIN_MIN,
            CARD_MARGIN_MAX,
        );
        let side_bar_margin = clamp_or(
            self.side_bar_margin,
            SIDE_BAR_MARGIN_DEFAULT,
            SIDE_BAR_MARGIN_MIN,
            SIDE_BAR_MARGIN_MAX,
        );
        let mut bottom_bar_height = clamp_or(
            self.bottom_bar_height,
            BOTTOM_BAR_HEIGHT_DEFAULT,
            BOTTOM_BAR_HEIGHT_MIN,
            BOTTOM_BAR_HEIGHT_MAX,
        );
        let bottom_bar_padding = clamp_or(
            self.bottom_bar_padding,
            BOTTOM_BAR_PADDING_DEFAULT,
            BOTTOM_BAR_PADDING_MIN,
            BOTTOM_BAR_PADDING_MAX,
        );
        let warning_padding = if has_warning_plate {
            match self.warning_padding.filter(|v| v.is_finite()) {
                Some(v) => v.clamp(WARNING_PADDING_MIN, WARNING_PADDING_MAX),
                None => 0.0,
            }
        } else {
            0.0
        };

        // Step down in table order (top_bar_height -> content_margin -> bottom_bar_height)
        // until content height inside content_margin reaches MIN_CONTENT_HEIGHT.
        let mut content_h = snapped_h - top_bar_height - bottom_bar_height - 2.0 * content_margin;
        if content_h < MIN_CONTENT_HEIGHT {
            let need = MIN_CONTENT_HEIGHT - content_h;
            let cut = need.min((top_bar_height - TOP_BAR_HEIGHT_MIN).max(0.0));
            top_bar_height -= cut;
            content_h += cut;
        }
        if content_h < MIN_CONTENT_HEIGHT {
            let need = MIN_CONTENT_HEIGHT - content_h;
            let max_cut_each = (content_margin - CONTENT_MARGIN_MIN).max(0.0);
            let cut_each = (need * 0.5).min(max_cut_each);
            content_margin -= cut_each;
            content_h += 2.0 * cut_each;
        }
        if content_h < MIN_CONTENT_HEIGHT {
            let need = MIN_CONTENT_HEIGHT - content_h;
            let cut = need.min((bottom_bar_height - BOTTOM_BAR_HEIGHT_MIN).max(0.0));
            bottom_bar_height -= cut;
            content_h += cut;
        }

        // Enforce horizontal content width inside content_margin (>= MIN_CONTENT_WIDTH).
        let mut content_w = snapped_w - SIDE_BAR_WIDTH - 2.0 * content_margin;
        if content_w < MIN_CONTENT_WIDTH {
            let need = MIN_CONTENT_WIDTH - content_w;
            let max_cut_each = (content_margin - CONTENT_MARGIN_MIN).max(0.0);
            let cut_each = (need * 0.5).min(max_cut_each);
            content_margin -= cut_each;
            content_w += 2.0 * cut_each;
            content_h += 2.0 * cut_each;
        }

        let floored = content_h < MIN_CONTENT_HEIGHT - 1e-3 || content_w < MIN_CONTENT_WIDTH - 1e-3;

        ResolvedMetrics {
            top_bar_height,
            top_bar_padding,
            content_margin,
            card_margin,
            side_bar_margin,
            bottom_bar_height,
            bottom_bar_padding,
            warning_padding,
            snapped_window: vec2(snapped_w, snapped_h),
            content_size: vec2(content_w.max(0.0), content_h.max(0.0)),
            floored,
        }
    }
}

fn snap_down(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else {
        (v / SNAP_STEP).floor() * SNAP_STEP
    }
}

fn clamp_or(val: Option<f32>, default: f32, min: f32, max: f32) -> f32 {
    val.filter(|v| v.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}

fn one_line(s: &str, max: usize) -> String {
    s.lines()
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(max)
        .collect()
}

/// `theme.json`'s `skin` object, preserving unknown keys and values on JSON round-trip (`[design]`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Skin(pub Map<String, Value>);

impl Skin {
    /// Creates an empty `skin` object stamped with [`SKIN_FORMAT`].
    pub fn new() -> Skin {
        let mut m = Map::new();
        m.insert("format".into(), Value::from(SKIN_FORMAT));
        Skin(m)
    }

    /// Reads `skin.format`, defaulting to `1` when missing or not a non-negative integer.
    pub fn format(&self) -> u64 {
        self.0.get("format").and_then(Value::as_u64).unwrap_or(1)
    }

    /// Returns `true` when `skin.format` is newer than [`SKIN_FORMAT`].
    pub fn is_newer_format(&self) -> bool {
        self.format() > SKIN_FORMAT
    }

    /// Reads optional `skin.author` (one line, up to [`MAX_SKIN_AUTHOR`] characters),
    /// matching `theme.json`'s `author` field so selectable skins can credit their author (`[design]`).
    pub fn author(&self) -> Option<String> {
        let raw = self.0.get("author").and_then(Value::as_str)?;
        let clean = one_line(raw, MAX_SKIN_AUTHOR);
        (!clean.is_empty()).then_some(clean)
    }

    /// Sets or removes `skin.author` (sanitized to one line, up to [`MAX_SKIN_AUTHOR`] characters) (`[design]`).
    pub fn set_author(&mut self, author: Option<&str>) {
        match author
            .map(|s| one_line(s, MAX_SKIN_AUTHOR))
            .filter(|s| !s.is_empty())
        {
            Some(clean) => {
                self.0.insert("author".into(), Value::String(clean));
            }
            None => {
                self.0.remove("author");
            }
        }
    }

    /// Reads `skin.metrics` when present as a JSON object.
    pub fn metrics(&self) -> Option<SkinMetrics> {
        self.0
            .get("metrics")
            .and_then(Value::as_object)
            .map(SkinMetrics::from_map)
    }

    /// Sets or removes `skin.metrics`, preserving unknown keys inside an existing `metrics` object.
    pub fn set_metrics(&mut self, metrics: Option<SkinMetrics>) {
        match metrics {
            Some(m) => {
                let existing = self.0.get("metrics").and_then(Value::as_object);
                let updated = m.to_map(existing);
                self.0.insert("metrics".into(), Value::Object(updated));
            }
            None => {
                self.0.remove("metrics");
            }
        }
    }

    /// Generic accessor for a top-level single part (`skin.<key>`).
    pub fn part(&self, key: &str) -> Option<SkinPart> {
        self.0
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .map(SkinPart)
    }

    /// Generic setter for a top-level single part (`skin.<key>`).
    pub fn set_part(&mut self, key: &str, part: Option<SkinPart>) {
        match part {
            Some(p) => {
                self.0.insert(key.into(), Value::Object(p.0));
            }
            None => {
                self.0.remove(key);
            }
        }
    }

    // Typed single-part accessors
    pub fn top_bar(&self) -> Option<SkinPart> {
        self.part("top_bar")
    }
    pub fn set_top_bar(&mut self, part: Option<SkinPart>) {
        self.set_part("top_bar", part);
    }

    pub fn side_bar(&self) -> Option<SkinPart> {
        self.part("side_bar")
    }
    pub fn set_side_bar(&mut self, part: Option<SkinPart>) {
        self.set_part("side_bar", part);
    }

    pub fn bottom_bar(&self) -> Option<SkinPart> {
        self.part("bottom_bar")
    }
    pub fn set_bottom_bar(&mut self, part: Option<SkinPart>) {
        self.set_part("bottom_bar", part);
    }

    pub fn top_bar_centre(&self) -> Option<SkinPart> {
        self.part("top_bar_centre")
    }
    pub fn set_top_bar_centre(&mut self, part: Option<SkinPart>) {
        self.set_part("top_bar_centre", part);
    }

    pub fn bottom_bar_strip(&self) -> Option<SkinPart> {
        self.part("bottom_bar_strip")
    }
    pub fn set_bottom_bar_strip(&mut self, part: Option<SkinPart>) {
        self.set_part("bottom_bar_strip", part);
    }

    pub fn message_frame(&self) -> Option<SkinPart> {
        self.part("message_frame")
    }
    pub fn set_message_frame(&mut self, part: Option<SkinPart>) {
        self.set_part("message_frame", part);
    }

    pub fn content_frame(&self) -> Option<SkinPart> {
        self.part("content_frame")
    }
    pub fn set_content_frame(&mut self, part: Option<SkinPart>) {
        self.set_part("content_frame", part);
    }

    pub fn content_decoration(&self) -> Option<SkinPart> {
        self.part("content_decoration")
    }
    pub fn set_content_decoration(&mut self, part: Option<SkinPart>) {
        self.set_part("content_decoration", part);
    }

    pub fn card_frame(&self) -> Option<SkinPart> {
        self.part("card_frame")
    }
    pub fn set_card_frame(&mut self, part: Option<SkinPart>) {
        self.set_part("card_frame", part);
    }

    pub fn text_box_frame(&self) -> Option<SkinPart> {
        self.part("text_box_frame")
    }
    pub fn set_text_box_frame(&mut self, part: Option<SkinPart>) {
        self.set_part("text_box_frame", part);
    }

    pub fn selected_marker(&self) -> Option<SkinPart> {
        self.part("selected_marker")
    }
    pub fn set_selected_marker(&mut self, part: Option<SkinPart>) {
        self.set_part("selected_marker", part);
    }

    pub fn heading_ornament(&self) -> Option<SkinPart> {
        self.part("heading_ornament")
    }
    pub fn set_heading_ornament(&mut self, part: Option<SkinPart>) {
        self.set_part("heading_ornament", part);
    }

    pub fn warning_plate(&self) -> Option<SkinPart> {
        self.part("warning_plate")
    }
    pub fn set_warning_plate(&mut self, part: Option<SkinPart>) {
        self.set_part("warning_plate", part);
    }

    // Nested button parts (Phase-3-aligned: main_button, button, page_button)
    fn nested_part(&self, group: &str, key: &str) -> Option<SkinPart> {
        self.0
            .get(group)
            .and_then(Value::as_object)
            .and_then(|m| m.get(key))
            .and_then(Value::as_object)
            .cloned()
            .map(SkinPart)
    }

    fn set_nested_part(&mut self, group: &str, key: &str, part: Option<SkinPart>) {
        match part {
            Some(p) => {
                let entry = self
                    .0
                    .entry(group.to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if !entry.is_object() {
                    *entry = Value::Object(Map::new());
                }
                if let Some(obj) = entry.as_object_mut() {
                    obj.insert(key.to_string(), Value::Object(p.0));
                }
            }
            None => {
                let empty = if let Some(obj) = self.0.get_mut(group).and_then(Value::as_object_mut)
                {
                    obj.remove(key);
                    obj.is_empty()
                } else {
                    false
                };
                if empty {
                    self.0.remove(group);
                }
            }
        }
    }

    pub fn main_button(&self, state: ButtonState) -> Option<SkinPart> {
        self.nested_part("main_button", state.key())
    }
    pub fn set_main_button(&mut self, state: ButtonState, part: Option<SkinPart>) {
        self.set_nested_part("main_button", state.key(), part);
    }

    pub fn button(&self, state: ButtonState) -> Option<SkinPart> {
        self.nested_part("button", state.key())
    }
    pub fn set_button(&mut self, state: ButtonState, part: Option<SkinPart>) {
        self.set_nested_part("button", state.key(), part);
    }

    pub fn page_button(&self, state: ButtonState) -> Option<SkinPart> {
        self.nested_part("page_button", state.key())
    }
    pub fn set_page_button(&mut self, state: ButtonState, part: Option<SkinPart>) {
        self.set_nested_part("page_button", state.key(), part);
    }

    pub fn icon(&self, key: &str) -> Option<SkinPart> {
        self.nested_part("icons", key)
    }
    pub fn set_icon(&mut self, key: &str, part: Option<SkinPart>) {
        self.set_nested_part("icons", key, part);
    }

    /// Recursively scans the entire `skin` JSON tree (including unknown parts and nested keys)
    /// for non-empty `"file"` strings, returning the deduplicated set of referenced file names.
    pub fn referenced_files(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        collect_files_in_map(&self.0, &mut out);
        out
    }
}

fn collect_files_in_map(map: &Map<String, Value>, out: &mut BTreeSet<String>) {
    for (k, v) in map {
        if k == "file" {
            if let Some(s) = v.as_str() {
                if !s.is_empty() {
                    out.insert(s.to_string());
                }
            }
        } else {
            collect_files_in_value(v, out);
        }
    }
}

fn collect_files_in_value(val: &Value, out: &mut BTreeSet<String>) {
    match val {
        Value::Object(m) => collect_files_in_map(m, out),
        Value::Array(arr) => {
            for item in arr {
                collect_files_in_value(item, out);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Nine-slice & tile geometry
// ---------------------------------------------------------------------------

/// Builds physical-pixel-snapped textured quads for a nine-slice skin part (`[design]`).
///
/// - Returns empty on non-positive or non-finite `dest`, zero `tex_size`, or non-positive/non-finite
///   `pixels_per_point` (never produces `NaN`).
/// - Snaps the origin and cumulative slice boundaries to physical pixels so adjacent quads share
///   exact edges.
/// - Scales insets proportionally when `left + right > width` or `top + bottom > height`.
/// - Applies a half-texel UV inset (`0.5 / tex_dim`) at interior cuts per axis only when that axis
///   is not drawn 1:1.
/// - Supports [`EdgeMode::Stretch`] (up to 9 quads) and [`EdgeMode::Tile`] (clamped per-tile UVs,
///   growing tile size if a tile count would pass [`MAX_TILES_PER_EDGE`]).
pub fn nine_slice(
    dest: Rect,
    tex_size: [u32; 2],
    insets: Insets,
    shrink: (f32, f32),
    density: u8,
    pixels_per_point: f32,
    edge: EdgeMode,
) -> Vec<SliceQuad> {
    if !is_valid_dest(dest)
        || tex_size[0] == 0
        || tex_size[1] == 0
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
    {
        return Vec::new();
    }

    let ppp = pixels_per_point;
    let ox_px = (dest.min.x * ppp).round();
    let oy_px = (dest.min.y * ppp).round();
    let end_x_px = (dest.max.x * ppp).round();
    let end_y_px = (dest.max.y * ppp).round();
    let w_px = end_x_px - ox_px;
    let h_px = end_y_px - oy_px;
    if !(ox_px.is_finite() && oy_px.is_finite() && end_x_px.is_finite() && end_y_px.is_finite())
        || !(w_px.is_finite() && h_px.is_finite())
        || w_px <= 0.0
        || h_px <= 0.0
    {
        return Vec::new();
    }

    let tex_w = tex_size[0] as f32;
    let tex_h = tex_size[1] as f32;
    let d = if density == 2 { 2.0_f32 } else { 1.0_f32 };
    let px_per_texel = ppp / d;

    // Scale insets by decoder shrink factor, then clamp to texture bounds preserving ratio.
    let [mut tl, mut tt, mut tr, mut tb] = insets.scale_for_shrink(shrink.0, shrink.1);
    // Extreme finite shrink factors can overflow to infinity; reject instead of producing NaN.
    if ![tl, tt, tr, tb].iter().all(|v| v.is_finite()) || !(tl + tr).is_finite() || !(tt + tb).is_finite() {
        return Vec::new();
    }
    if tl + tr > tex_w && (tl + tr) > 0.0 {
        let s = tex_w / (tl + tr);
        tl *= s;
        tr *= s;
    }
    if tt + tb > tex_h && (tt + tb) > 0.0 {
        let s = tex_h / (tt + tb);
        tt *= s;
        tb *= s;
    }

    // Destination inset extents in physical pixels, scaled proportionally when corners exceed dest.
    let mut dl_px = tl * px_per_texel;
    let mut dr_px = tr * px_per_texel;
    let sum_x = dl_px + dr_px;
    // Reject before scaling: an infinite extent times `w_px / inf` would make an intermediate NaN.
    if !(dl_px.is_finite() && dr_px.is_finite() && sum_x.is_finite()) {
        return Vec::new();
    }
    if sum_x > w_px && sum_x > 0.0 {
        let s = w_px / sum_x;
        dl_px *= s;
        dr_px *= s;
    }

    let mut dt_px = tt * px_per_texel;
    let mut db_px = tb * px_per_texel;
    if !(dt_px.is_finite() && db_px.is_finite() && (dt_px + db_px).is_finite()) {
        return Vec::new();
    }
    let sum_y = dt_px + db_px;
    if sum_y > h_px && sum_y > 0.0 {
        let s = h_px / sum_y;
        dt_px *= s;
        db_px *= s;
    }

    // Cumulative physical-pixel boundaries.
    let x_px = [
        ox_px,
        (ox_px + dl_px).round().clamp(ox_px, end_x_px),
        (end_x_px - dr_px).round().clamp((ox_px + dl_px).round().clamp(ox_px, end_x_px), end_x_px),
        end_x_px,
    ];
    let y_px = [
        oy_px,
        (oy_px + dt_px).round().clamp(oy_px, end_y_px),
        (end_y_px - db_px).round().clamp((oy_px + dt_px).round().clamp(oy_px, end_y_px), end_y_px),
        end_y_px,
    ];

    let x_pt = [
        x_px[0] / ppp,
        x_px[1] / ppp,
        x_px[2] / ppp,
        x_px[3] / ppp,
    ];
    let y_pt = [
        y_px[0] / ppp,
        y_px[1] / ppp,
        y_px[2] / ppp,
        y_px[3] / ppp,
    ];

    let u_bounds = [0.0_f32, (tl / tex_w).clamp(0.0, 1.0), ((tex_w - tr) / tex_w).clamp(0.0, 1.0), 1.0_f32];
    let v_bounds = [0.0_f32, (tt / tex_h).clamp(0.0, 1.0), ((tex_h - tb) / tex_h).clamp(0.0, 1.0), 1.0_f32];
    let tex_x_spans = [tl, (tex_w - tl - tr).max(0.0), tr];
    let tex_y_spans = [tt, (tex_h - tt - tb).max(0.0), tb];

    let mut quads = Vec::with_capacity(9);

    for row in 0..3 {
        let seg_h_px = y_px[row + 1] - y_px[row];
        if seg_h_px <= 0.0 {
            continue;
        }
        for col in 0..3 {
            let seg_w_px = x_px[col + 1] - x_px[col];
            if seg_w_px <= 0.0 {
                continue;
            }

            let tile_x = edge == EdgeMode::Tile && col == 1 && (row == 0 || row == 2);
            let tile_y = edge == EdgeMode::Tile && row == 1 && (col == 0 || col == 2);

            if tile_x {
                let (v0, v1) = segment_uv(
                    v_bounds[row],
                    v_bounds[row + 1],
                    row > 0,
                    row < 2,
                    seg_h_px,
                    tex_y_spans[row],
                    tex_h,
                );
                emit_tiled_span(
                    x_px[col],
                    x_px[col + 1],
                    tex_x_spans[col],
                    px_per_texel,
                    u_bounds[col],
                    u_bounds[col + 1],
                    col > 0,
                    col < 2,
                    tex_w,
                    ppp,
                    |xa, xb, ua, ub| {
                        quads.push(SliceQuad {
                            rect: Rect::from_min_max(pos2(xa, y_pt[row]), pos2(xb, y_pt[row + 1])),
                            uv: Rect::from_min_max(pos2(ua, v0), pos2(ub, v1)),
                        });
                    },
                );
            } else if tile_y {
                let (u0, u1) = segment_uv(
                    u_bounds[col],
                    u_bounds[col + 1],
                    col > 0,
                    col < 2,
                    seg_w_px,
                    tex_x_spans[col],
                    tex_w,
                );
                emit_tiled_span(
                    y_px[row],
                    y_px[row + 1],
                    tex_y_spans[row],
                    px_per_texel,
                    v_bounds[row],
                    v_bounds[row + 1],
                    row > 0,
                    row < 2,
                    tex_h,
                    ppp,
                    |ya, yb, va, vb| {
                        quads.push(SliceQuad {
                            rect: Rect::from_min_max(pos2(x_pt[col], ya), pos2(x_pt[col + 1], yb)),
                            uv: Rect::from_min_max(pos2(u0, va), pos2(u1, vb)),
                        });
                    },
                );
            } else {
                let (u0, u1) = segment_uv(
                    u_bounds[col],
                    u_bounds[col + 1],
                    col > 0,
                    col < 2,
                    seg_w_px,
                    tex_x_spans[col],
                    tex_w,
                );
                let (v0, v1) = segment_uv(
                    v_bounds[row],
                    v_bounds[row + 1],
                    row > 0,
                    row < 2,
                    seg_h_px,
                    tex_y_spans[row],
                    tex_h,
                );
                quads.push(SliceQuad {
                    rect: Rect::from_min_max(pos2(x_pt[col], y_pt[row]), pos2(x_pt[col + 1], y_pt[row + 1])),
                    uv: Rect::from_min_max(pos2(u0, v0), pos2(u1, v1)),
                });
            }
        }
    }

    quads
}

/// Builds physical-pixel-snapped tiled quads for a whole-picture strip (`bottom_bar_strip`) (`[design]`).
///
/// Uses clamped per-tile UVs (no GPU repeat wrap, so GLES 2 non-power-of-two textures work)
/// and caps each axis at [`MAX_TILES_PER_EDGE`] (64) tiles by growing the tile size when needed.
pub fn tiles(
    dest: Rect,
    tex_size: [u32; 2],
    density: u8,
    pixels_per_point: f32,
) -> Vec<SliceQuad> {
    if !is_valid_dest(dest)
        || tex_size[0] == 0
        || tex_size[1] == 0
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
    {
        return Vec::new();
    }

    let ppp = pixels_per_point;
    let x0_px = (dest.min.x * ppp).round();
    let y0_px = (dest.min.y * ppp).round();
    let x1_px = (dest.max.x * ppp).round();
    let y1_px = (dest.max.y * ppp).round();
    if !(x0_px.is_finite() && y0_px.is_finite() && x1_px.is_finite() && y1_px.is_finite())
        || !((x1_px - x0_px).is_finite() && (y1_px - y0_px).is_finite())
        || x1_px <= x0_px
        || y1_px <= y0_px
    {
        return Vec::new();
    }

    let tex_w = tex_size[0] as f32;
    let tex_h = tex_size[1] as f32;
    let d = if density == 2 { 2.0_f32 } else { 1.0_f32 };
    let px_per_texel = ppp / d;

    let mut xs = Vec::new();
    emit_tiled_span(
        x0_px,
        x1_px,
        tex_w,
        px_per_texel,
        0.0,
        1.0,
        false,
        false,
        tex_w,
        ppp,
        |xa, xb, ua, ub| xs.push((xa, xb, ua, ub)),
    );

    let mut ys = Vec::new();
    emit_tiled_span(
        y0_px,
        y1_px,
        tex_h,
        px_per_texel,
        0.0,
        1.0,
        false,
        false,
        tex_h,
        ppp,
        |ya, yb, va, vb| ys.push((ya, yb, va, vb)),
    );

    let mut quads = Vec::with_capacity(xs.len() * ys.len());
    for &(ya, yb, va, vb) in &ys {
        for &(xa, xb, ua, ub) in &xs {
            quads.push(SliceQuad {
                rect: Rect::from_min_max(pos2(xa, ya), pos2(xb, yb)),
                uv: Rect::from_min_max(pos2(ua, va), pos2(ub, vb)),
            });
        }
    }
    quads
}

fn is_valid_dest(dest: Rect) -> bool {
    dest.min.x.is_finite()
        && dest.min.y.is_finite()
        && dest.max.x.is_finite()
        && dest.max.y.is_finite()
        && dest.width() > 0.0
        && dest.height() > 0.0
}

/// Computes `[uv_min, uv_max]` for one 1D segment, applying a half-texel inset at interior cuts
/// only when the segment is not drawn 1:1 on this axis.
fn segment_uv(
    raw_min: f32,
    raw_max: f32,
    interior_min: bool,
    interior_max: bool,
    dest_px: f32,
    tex_span: f32,
    tex_dim: f32,
) -> (f32, f32) {
    let is_one_to_one = (dest_px - tex_span).abs() < 1e-3;
    if is_one_to_one || tex_dim <= 0.0 {
        return (raw_min, raw_max);
    }
    let half = 0.5 / tex_dim;
    // Only cuts strictly inside (0, 1) are interior; outer texture borders keep their UV.
    let interior_min = interior_min && raw_min > 0.0 && raw_min < 1.0;
    let interior_max = interior_max && raw_max > 0.0 && raw_max < 1.0;
    let a = if interior_min {
        (raw_min + half).min(1.0)
    } else {
        raw_min
    };
    let b = if interior_max {
        (raw_max - half).max(0.0)
    } else {
        raw_max
    };
    if a <= b {
        (a, b)
    } else {
        let mid = ((raw_min + raw_max) * 0.5).clamp(0.0, 1.0);
        (mid, mid)
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_tiled_span<F: FnMut(f32, f32, f32, f32)>(
    start_px: f32,
    end_px: f32,
    tile_tex: f32,
    px_per_texel: f32,
    raw_u_min: f32,
    raw_u_max: f32,
    interior_min: bool,
    interior_max: bool,
    tex_dim: f32,
    ppp: f32,
    mut emit: F,
) {
    let span_px = end_px - start_px;
    if span_px <= 0.0 {
        return;
    }

    let natural_tile_px = tile_tex * px_per_texel;
    if !natural_tile_px.is_finite() || natural_tile_px <= 0.0 {
        let (u0, u1) = segment_uv(
            raw_u_min,
            raw_u_max,
            interior_min,
            interior_max,
            span_px,
            tile_tex,
            tex_dim,
        );
        emit(start_px / ppp, end_px / ppp, u0, u1);
        return;
    }

    let raw_count = (span_px / natural_tile_px).ceil();
    if raw_count > MAX_TILES_PER_EDGE as f32 {
        // Grow tile size so exactly MAX_TILES_PER_EDGE tiles cover the span.
        let count = MAX_TILES_PER_EDGE;
        let grown_tile_px = span_px / count as f32;
        let (u0, u1) = segment_uv(
            raw_u_min,
            raw_u_max,
            interior_min,
            interior_max,
            grown_tile_px,
            tile_tex,
            tex_dim,
        );
        let mut prev_px = start_px;
        for i in 0..count {
            let next_px = if i + 1 == count {
                end_px
            } else {
                (start_px + (span_px * (i + 1) as f32 / count as f32))
                    .round()
                    .clamp(prev_px, end_px)
            };
            if next_px > prev_px {
                emit(prev_px / ppp, next_px / ppp, u0, u1);
                prev_px = next_px;
            }
        }
    } else {
        let count = (raw_count as usize).max(1);
        let (full_u0, full_u1) = segment_uv(
            raw_u_min,
            raw_u_max,
            interior_min,
            interior_max,
            natural_tile_px,
            tile_tex,
            tex_dim,
        );
        let mut prev_px = start_px;
        for i in 0..count {
            let next_px = if i + 1 == count {
                end_px
            } else {
                (start_px + (i + 1) as f32 * natural_tile_px)
                    .round()
                    .clamp(prev_px, end_px)
            };
            if next_px <= prev_px {
                continue;
            }
            let tile_w_px = next_px - prev_px;
            let u1 = if i + 1 == count && tile_w_px < natural_tile_px {
                let frac = (tile_w_px / natural_tile_px).clamp(0.0, 1.0);
                full_u0 + (full_u1 - full_u0) * frac
            } else {
                full_u1
            };
            emit(prev_px / ppp, next_px / ppp, full_u0, u1);
            prev_px = next_px;
        }
    }
}

// ---------------------------------------------------------------------------
// Texture & disk budget planner
// ---------------------------------------------------------------------------

/// Maximum texture side (in pixels) for `kind`, clamped to the GPU's `max_texture_side` (`[design]`).
pub fn part_max_side(kind: PartKind, max_texture_side: u32) -> u32 {
    let cap = match kind {
        PartKind::TopBar
        | PartKind::SideBar
        | PartKind::BottomBar
        | PartKind::TopBarCentre
        | PartKind::BottomBarStrip => 3840,
        PartKind::MessageFrame
        | PartKind::ContentFrame
        | PartKind::CardFrame
        | PartKind::TextBoxFrame
        | PartKind::WarningPlate
        | PartKind::MainButton
        | PartKind::Button
        | PartKind::PageButton => 1024,
        PartKind::ContentDecoration
        | PartKind::Icon
        | PartKind::SelectedMarker
        | PartKind::HeadingOrnament => 256,
    };
    cap.min(max_texture_side)
}

/// GPU texture memory estimate in bytes for a post-shrink `width x height` RGBA8 texture (`[design]`).
///
/// Multiplies by ceiling `133/100` when `mipmaps` is `true`.
pub fn texture_bytes(width: u32, height: u32, mipmaps: bool) -> u64 {
    let base = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if mipmaps {
        base.saturating_mul(133).div_ceil(100)
    } else {
        base
    }
}

/// One candidate skin part submitted to [`admit_parts`] in deterministic table order (`[design]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetItem {
    pub key: String,
    pub kind: PartKind,
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub mipmaps: bool,
    pub disk_bytes: u64,
}

/// Admission result for one [`BudgetItem`] (`[design]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetOutcome {
    Admitted,
    OverTextureBudget,
    OverDiskCap,
}

/// Per-item decision returned by [`admit_parts`] (`[design]`).
///
/// `disk_bytes` records the marginal disk bytes counted for this item (`0` when `file` was
/// already admitted by an earlier item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetDecision {
    pub key: String,
    pub file: String,
    pub texture_bytes: u64,
    pub disk_bytes: u64,
    pub outcome: BudgetOutcome,
}

/// Evaluates `items` in deterministic table order against `texture_budget` and `disk_cap` (`[design]`).
///
/// Texture bytes are checked first (from header dimensions before decoding); disk bytes are
/// deduplicated by `file` name so a file referenced by multiple parts is counted once.
pub fn admit_parts(
    items: &[BudgetItem],
    texture_budget: u64,
    disk_cap: u64,
) -> Vec<BudgetDecision> {
    let mut used_texture: u64 = 0;
    let mut used_disk: u64 = 0;
    let mut seen_files: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());

    for item in items {
        let tex = texture_bytes(item.width, item.height, item.mipmaps);
        let add_disk = if seen_files.contains(item.file.as_str()) {
            0
        } else {
            item.disk_bytes
        };

        let outcome = if used_texture.saturating_add(tex) > texture_budget {
            BudgetOutcome::OverTextureBudget
        } else if used_disk.saturating_add(add_disk) > disk_cap {
            BudgetOutcome::OverDiskCap
        } else {
            used_texture = used_texture.saturating_add(tex);
            used_disk = used_disk.saturating_add(add_disk);
            seen_files.insert(item.file.as_str());
            BudgetOutcome::Admitted
        };

        out.push(BudgetDecision {
            key: item.key.clone(),
            file: item.file.clone(),
            texture_bytes: tex,
            disk_bytes: add_disk,
            outcome,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_quads_valid(quads: &[SliceQuad], dest: Rect, ppp: f32) {
        let x0 = (dest.min.x * ppp).round() / ppp;
        let y0 = (dest.min.y * ppp).round() / ppp;
        let x1 = (dest.max.x * ppp).round() / ppp;
        let y1 = (dest.max.y * ppp).round() / ppp;
        let expected_area = f64::from(x1 - x0) * f64::from(y1 - y0);

        let mut area_sum = 0.0_f64;
        for q in quads {
            assert!(q.rect.min.x.is_finite() && q.rect.min.y.is_finite());
            assert!(q.rect.max.x.is_finite() && q.rect.max.y.is_finite());
            assert!(q.rect.width() > 0.0 && q.rect.height() > 0.0);
            assert!(q.rect.min.x >= x0 - 1e-5 && q.rect.max.x <= x1 + 1e-5);
            assert!(q.rect.min.y >= y0 - 1e-5 && q.rect.max.y <= y1 + 1e-5);

            assert!(q.uv.min.x.is_finite() && q.uv.min.y.is_finite());
            assert!(q.uv.max.x.is_finite() && q.uv.max.y.is_finite());
            assert!(q.uv.min.x >= 0.0 && q.uv.min.x <= q.uv.max.x && q.uv.max.x <= 1.0);
            assert!(q.uv.min.y >= 0.0 && q.uv.min.y <= q.uv.max.y && q.uv.max.y <= 1.0);
            area_sum += f64::from(q.rect.width()) * f64::from(q.rect.height());
        }
        let tol = (expected_area * 1e-5).max(1e-3);
        assert!(
            (area_sum - expected_area).abs() <= tol,
            "area mismatch: sum={area_sum} expected={expected_area} dest={dest:?} ppp={ppp}"
        );
    }

    #[test]
    fn nine_slice_sweep_shared_edges_area_and_monotonic_uvs() {
        let rects = [
            Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 80.0)),
            Rect::from_min_size(pos2(13.3, 27.7), vec2(150.5, 44.2)),
            Rect::from_min_size(pos2(10.0, 10.0), vec2(20.0, 14.0)),
            Rect::from_min_size(pos2(5.25, 9.75), vec2(600.0, 320.0)),
        ];
        let inset_cases = [
            Insets::ZERO,
            Insets::new(12, 12, 12, 12),
            Insets::new(8, 16, 24, 6),
            Insets::new(40, 40, 40, 40),
            Insets::new(100, 100, 100, 100), // exceeds small dest and texture
        ];
        let ppps = [0.75_f32, 1.0, 1.25, 1.5, 2.0];
        let densities = [1_u8, 2];

        for &dest in &rects {
            for &insets in &inset_cases {
                for &density in &densities {
                    for &ppp in &ppps {
                        let quads = nine_slice(
                            dest,
                            [64, 64],
                            insets,
                            (1.0, 1.0),
                            density,
                            ppp,
                            EdgeMode::Stretch,
                        );
                        assert!(!quads.is_empty());
                        assert!(quads.len() <= 9);
                        assert_quads_valid(&quads, dest, ppp);

                        // Group by row (exact min.y) and verify shared horizontal edges & monotonic U.
                        let mut rows: Vec<Vec<SliceQuad>> = Vec::new();
                        for &q in &quads {
                            if let Some(row) = rows
                                .iter_mut()
                                .find(|r| r[0].rect.min.y.to_bits() == q.rect.min.y.to_bits())
                            {
                                row.push(q);
                            } else {
                                rows.push(vec![q]);
                            }
                        }

                        // Rows share exact vertical boundaries and monotonic V.
                        for pair in rows.windows(2) {
                            assert_eq!(
                                pair[0][0].rect.max.y.to_bits(),
                                pair[1][0].rect.min.y.to_bits(),
                                "adjacent rows must share exact y edge"
                            );
                            assert!(pair[0][0].uv.max.y <= pair[1][0].uv.min.y + 1e-6);
                        }

                        // Within each row, adjacent quads share exact x edge and monotonic U.
                        let x0 = (dest.min.x * ppp).round() / ppp;
                        let x1 = (dest.max.x * ppp).round() / ppp;
                        for row in &rows {
                            assert_eq!(row.first().unwrap().rect.min.x.to_bits(), x0.to_bits());
                            assert_eq!(row.last().unwrap().rect.max.x.to_bits(), x1.to_bits());
                            let width_sum: f32 = row.iter().map(|q| q.rect.width()).sum();
                            assert!((width_sum - (x1 - x0)).abs() <= 1e-4);
                            for pair in row.windows(2) {
                                assert_eq!(
                                    pair[0].rect.max.x.to_bits(),
                                    pair[1].rect.min.x.to_bits(),
                                    "adjacent quads in a row must share exact x edge"
                                );
                                assert!(pair[0].uv.max.x <= pair[1].uv.min.x + 1e-6);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn nine_slice_and_tiles_degenerate_inputs_empty_no_nans() {
        let bad_rects = [
            Rect::from_min_size(pos2(0.0, 0.0), vec2(0.0, 0.0)),
            Rect::from_min_size(pos2(10.0, 10.0), vec2(0.0, 50.0)),
            Rect::from_min_size(pos2(10.0, 10.0), vec2(50.0, 0.0)),
            Rect::from_min_max(pos2(50.0, 50.0), pos2(10.0, 10.0)), // inverted
            Rect::from_min_size(pos2(0.0, 0.0), vec2(0.1, 0.1)),    // rounds to 0 px at 1x
            Rect::from_min_size(pos2(f32::NAN, 0.0), vec2(100.0, 100.0)),
            Rect::from_min_size(pos2(0.0, 0.0), vec2(f32::INFINITY, 100.0)),
        ];
        for r in bad_rects {
            assert!(nine_slice(r, [64, 64], Insets::new(8, 8, 8, 8), (1.0, 1.0), 1, 1.0, EdgeMode::Stretch).is_empty());
            assert!(nine_slice(r, [64, 64], Insets::new(8, 8, 8, 8), (1.0, 1.0), 1, 1.0, EdgeMode::Tile).is_empty());
            assert!(tiles(r, [64, 64], 1, 1.0).is_empty());
        }

        let ok = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 50.0));
        assert!(nine_slice(ok, [0, 64], Insets::ZERO, (1.0, 1.0), 1, 1.0, EdgeMode::Stretch).is_empty());
        assert!(nine_slice(ok, [64, 0], Insets::ZERO, (1.0, 1.0), 1, 1.0, EdgeMode::Stretch).is_empty());
        assert!(nine_slice(ok, [64, 64], Insets::ZERO, (1.0, 1.0), 1, 0.0, EdgeMode::Stretch).is_empty());
        assert!(nine_slice(ok, [64, 64], Insets::ZERO, (1.0, 1.0), 1, -1.0, EdgeMode::Stretch).is_empty());
        assert!(nine_slice(ok, [64, 64], Insets::ZERO, (1.0, 1.0), 1, f32::NAN, EdgeMode::Stretch).is_empty());
        assert!(tiles(ok, [0, 64], 1, 1.0).is_empty());
        assert!(tiles(ok, [64, 64], 1, 0.0).is_empty());
    }

    #[test]
    fn tile_mode_caps_at_64_and_covers_dest() {
        // Huge dest with tiny 4 px tile center -> would need > 64 tiles without growth.
        let dest = Rect::from_min_size(pos2(0.0, 0.0), vec2(2000.0, 200.0));
        let quads = nine_slice(
            dest,
            [12, 12],
            Insets::new(4, 4, 4, 4),
            (1.0, 1.0),
            1,
            1.0,
            EdgeMode::Tile,
        );
        // Max quads: 4 corners + 1 center + 4 edges * 64 tiles = 261
        assert!(quads.len() <= 4 + 1 + 4 * MAX_TILES_PER_EDGE);
        // Top edge row has min.y == 0.0: 2 corners + <= 64 tiles = <= 66
        let top_row_count = quads
            .iter()
            .filter(|q| q.rect.min.y.to_bits() == 0.0_f32.to_bits())
            .count();
        assert!(top_row_count <= 2 + MAX_TILES_PER_EDGE);
        assert!(top_row_count > 3, "top edge should be tiled");
        assert_quads_valid(&quads, dest, 1.0);

        // Whole-strip tiles() with 4x4 texture over 1000x1000 dest -> capped at 64x64.
        let strip = Rect::from_min_size(pos2(4.0, 8.0), vec2(1000.0, 40.0));
        let strip_quads = tiles(strip, [4, 40], 1, 1.0);
        assert_eq!(strip_quads.len(), MAX_TILES_PER_EDGE);
        assert_quads_valid(&strip_quads, strip, 1.0);
    }

    #[test]
    fn exif_orientation_6_uneven_insets_and_shrink_scale_right_axes() {
        // Suppose raw photo is 4000x2000; EXIF orientation 6 rotates 90 deg CW to upright 2000x4000.
        // Decoder shrinks upright 2000x4000 to fit 1024 px cap -> 512x1024, shrink = (0.256, 0.256).
        // Uneven upright insets: left=100, top=200, right=50, bottom=400.
        let upright_insets = Insets::new(100, 200, 50, 400);
        let shrink = (512.0_f32 / 2000.0, 1024.0_f32 / 4000.0);
        let scaled = upright_insets.scale_for_shrink(shrink.0, shrink.1);
        assert!((scaled[0] - 25.6).abs() < 1e-4);
        assert!((scaled[1] - 51.2).abs() < 1e-4);
        assert!((scaled[2] - 12.8).abs() < 1e-4);
        assert!((scaled[3] - 102.4).abs() < 1e-4);

        let dest = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 400.0));
        let quads = nine_slice(
            dest,
            [512, 1024],
            upright_insets,
            shrink,
            1,
            1.0,
            EdgeMode::Stretch,
        );
        assert_eq!(quads.len(), 9);
        assert_quads_valid(&quads, dest, 1.0);
        // Top-left corner width should round from 25.6 -> 26, height from 51.2 -> 51.
        assert_eq!(quads[0].rect.width(), 26.0);
        assert_eq!(quads[0].rect.height(), 51.0);
        // Bottom-right corner width should round from 12.8 -> 13, height from 102.4 -> 102.
        assert_eq!(quads[8].rect.width(), 13.0);
        assert_eq!(quads[8].rect.height(), 102.0);
    }

    #[test]
    fn metrics_resolve_clamps_snaps_scale_back_and_floors() {
        // At 900 x 560 with all metrics at max, scale-back enforces >= 300 px content height
        // and >= 500 px content width, snapping 900 -> 896 and 560 -> 560.
        let max_m = SkinMetrics::max_all();
        let res = max_m.resolve_for_window(vec2(900.0, 560.0), true);
        assert_eq!(res.snapped_window, vec2(896.0, 560.0));
        assert!(!res.floored);
        assert!(res.content_size.y >= MIN_CONTENT_HEIGHT);
        assert!(res.content_size.x >= MIN_CONTENT_WIDTH);
        assert_eq!(res.top_bar_height, TOP_BAR_HEIGHT_MIN);
        assert_eq!(res.warning_padding, WARNING_PADDING_MAX);

        // Without a warning plate, warning_padding is always 0.
        let no_warn = max_m.resolve_for_window(vec2(1280.0, 800.0), false);
        assert_eq!(no_warn.warning_padding, 0.0);

        // Snap stability: 900..=903 all snap to 896.
        let r1 = max_m.resolve_for_window(vec2(900.0, 560.0), true);
        let r2 = max_m.resolve_for_window(vec2(903.9, 567.9), true);
        assert_eq!(r1, r2);

        // Impossibly tiny window sets floored = true and holds minimums.
        let tiny = max_m.resolve_for_window(vec2(300.0, 200.0), true);
        assert!(tiny.floored);
        assert_eq!(tiny.top_bar_height, TOP_BAR_HEIGHT_MIN);
        assert_eq!(tiny.content_margin, CONTENT_MARGIN_MIN);
        assert_eq!(tiny.bottom_bar_height, BOTTOM_BAR_HEIGHT_MIN);
    }

    #[test]
    fn skin_json_roundtrip_unknown_keys_referenced_files_and_64kb_cap() {
        let raw = serde_json::json!({
            "format": 1,
            "future_flag": true,
            "metrics": {
                "top_bar_height": 96,
                "future_metric": 42
            },
            "top_bar": {
                "file": "skin-top_bar.png",
                "insets": [12, 8, 12, 8],
                "edge": "tile",
                "density": 3,
                "extra_part_key": "keep_me"
            },
            "button": {
                "normal": { "file": "shared.png", "insets": [6, 6, 6, 6], "copied": true },
                "hovered": { "file": "shared.png", "copied": true }
            },
            "future_part": {
                "nested": [{ "file": "from-future-part.webp" }]
            }
        });

        let mut skin = Skin(raw.as_object().unwrap().clone());
        assert_eq!(skin.format(), 1);
        assert!(!skin.is_newer_format());

        // Unknown density reads as 1 while staying raw (3) in the map.
        let top = skin.top_bar().unwrap();
        assert_eq!(top.density(), 1);
        assert_eq!(top.0.get("density"), Some(&Value::from(3)));
        assert_eq!(top.edge(), EdgeMode::Tile);
        assert_eq!(top.insets(), Insets::new(12, 8, 12, 8));

        // referenced_files deduplicates shared files and finds files in unknown parts.
        let files = skin.referenced_files();
        assert_eq!(
            files,
            BTreeSet::from([
                "from-future-part.webp".to_string(),
                "shared.png".to_string(),
                "skin-top_bar.png".to_string(),
            ])
        );

        // Updating metrics preserves unknown keys inside metrics and top-level skin.
        let mut m = skin.metrics().unwrap();
        m.bottom_bar_height = Some(80.0);
        skin.set_metrics(Some(m));
        let serialized = serde_json::to_string_pretty(&Value::Object(skin.0.clone())).unwrap();
        let reparsed: Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reparsed["future_flag"], Value::Bool(true));
        assert_eq!(reparsed["metrics"]["future_metric"], Value::from(42));
        assert_eq!(reparsed["top_bar"]["extra_part_key"], Value::from("keep_me"));
        assert_eq!(reparsed["top_bar"]["density"], Value::from(3));

        // Newer format detection.
        let mut newer = Skin::new();
        newer.0.insert("format".into(), Value::from(SKIN_FORMAT + 1));
        assert!(newer.is_newer_format());

        // Max-sized full skin with 255-character filenames serializes well under 64 KB.
        let long_name = format!("{}.png", "a".repeat(251));
        assert_eq!(long_name.len(), 255);
        let mut full = Skin::new();
        full.set_metrics(Some(SkinMetrics::max_all()));
        let mut part = SkinPart::new(&long_name, true);
        part.set_insets(Insets::new(16, 16, 16, 16));
        part.set_edge(EdgeMode::Tile);
        part.set_fit(StripFit::Contain);
        part.set_density(2);
        part.set_anchor(Anchor::BottomRight);

        full.set_top_bar(Some(part.clone()));
        full.set_side_bar(Some(part.clone()));
        full.set_bottom_bar(Some(part.clone()));
        full.set_top_bar_centre(Some(part.clone()));
        full.set_bottom_bar_strip(Some(part.clone()));
        full.set_message_frame(Some(part.clone()));
        full.set_content_frame(Some(part.clone()));
        full.set_content_decoration(Some(part.clone()));
        full.set_card_frame(Some(part.clone()));
        full.set_text_box_frame(Some(part.clone()));
        full.set_selected_marker(Some(part.clone()));
        full.set_heading_ornament(Some(part.clone()));
        full.set_warning_plate(Some(part.clone()));
        for state in ButtonState::ALL {
            full.set_main_button(state, Some(part.clone()));
            full.set_button(state, Some(part.clone()));
            full.set_page_button(state, Some(part.clone()));
        }
        for key in ICON_KEYS {
            full.set_icon(key, Some(part.clone()));
        }

        let pretty = serde_json::to_string_pretty(&Value::Object(full.0)).unwrap();
        assert!(
            pretty.len() < 64 * 1024,
            "full skin with 255-char filenames exceeded 64 KB: {} bytes",
            pretty.len()
        );
    }

    #[test]
    fn budget_planner_enforces_texture_budget_and_deduplicated_disk_cap() {
        assert_eq!(part_max_side(PartKind::TopBar, 8192), 3840);
        assert_eq!(part_max_side(PartKind::TopBar, 2048), 2048);
        assert_eq!(part_max_side(PartKind::Button, 8192), 1024);
        assert_eq!(part_max_side(PartKind::Icon, 8192), 256);

        // 1024x1024 RGBA8 = 4 MiB; with mipmaps = ceil(4 MiB * 133 / 100).
        let base = texture_bytes(1024, 1024, false);
        assert_eq!(base, 4 * 1024 * 1024);
        assert_eq!(
            texture_bytes(1024, 1024, true),
            (4 * 1024 * 1024 * 133_u64).div_ceil(100)
        );

        let items = vec![
            BudgetItem {
                key: "top_bar".into(),
                kind: PartKind::TopBar,
                file: "bar.png".into(),
                width: 3840,
                height: 2048,
                mipmaps: false, // 30 MiB
                disk_bytes: 120 * 1024 * 1024,
            },
            BudgetItem {
                key: "bottom_bar".into(),
                kind: PartKind::BottomBar,
                file: "bar.png".into(), // shared file: 0 additional disk bytes!
                width: 3840,
                height: 2048,
                mipmaps: false, // +30 MiB = 60 MiB <= 64 MiB
                disk_bytes: 120 * 1024 * 1024,
            },
            BudgetItem {
                key: "content_frame".into(),
                kind: PartKind::ContentFrame,
                file: "content.png".into(),
                width: 1024,
                height: 1024,
                mipmaps: true, // ~5.32 MiB -> 65.32 MiB > 64 MiB
                disk_bytes: 10 * 1024 * 1024,
            },
            BudgetItem {
                key: "card_frame".into(),
                kind: PartKind::CardFrame,
                file: "huge_disk.png".into(),
                width: 256,
                height: 256,
                mipmaps: false, // 256 KiB -> fits texture budget, but 120 + 90 = 210 > 200 MiB disk cap
                disk_bytes: 90 * 1024 * 1024,
            },
            BudgetItem {
                key: "icon_home".into(),
                kind: PartKind::Icon,
                file: "home.png".into(),
                width: 128,
                height: 128,
                mipmaps: false, // 64 KiB -> fits both budgets
                disk_bytes: 5 * 1024 * 1024,
            },
        ];

        let decisions = admit_parts(&items, SKIN_TEXTURE_BUDGET, SKIN_DISK_CAP);
        assert_eq!(decisions.len(), 5);
        assert_eq!(decisions[0].outcome, BudgetOutcome::Admitted);
        assert_eq!(decisions[0].disk_bytes, 120 * 1024 * 1024);
        assert_eq!(decisions[1].outcome, BudgetOutcome::Admitted);
        assert_eq!(decisions[1].disk_bytes, 0);
        assert_eq!(decisions[2].outcome, BudgetOutcome::OverTextureBudget);
        assert_eq!(decisions[3].outcome, BudgetOutcome::OverDiskCap);
        assert_eq!(decisions[4].outcome, BudgetOutcome::Admitted);
    }

    #[test]
    fn nine_slice_zero_insets_keep_outer_uv_edges() {
        let dest = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 80.0));
        let quads = nine_slice(dest, [64, 64], Insets::ZERO, (1.0, 1.0), 1, 1.0, EdgeMode::Stretch);
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0].uv, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
    }

    #[test]
    fn nine_slice_three_slice_zero_vertical_insets_keep_outer_v() {
        let dest = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 48.0));
        let quads = nine_slice(dest, [64, 32], Insets::new(8, 0, 8, 0), (1.0, 1.0), 1, 1.0, EdgeMode::Stretch);
        assert_eq!(quads.len(), 3);
        for q in &quads {
            assert_eq!(q.uv.min.y, 0.0);
            assert_eq!(q.uv.max.y, 1.0);
        }
        assert_eq!(quads[0].uv.min.x, 0.0);
        assert_eq!(quads[2].uv.max.x, 1.0);
    }

    #[test]
    fn nine_slice_overflowing_inputs_return_empty_without_nan() {
        let dest = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        let q = nine_slice(dest, [64, 64], Insets::new(u32::MAX, 0, 0, 0), (1e30, 1.0), 1, 1.0, EdgeMode::Stretch);
        assert!(q.is_empty());
        let huge = Rect::from_min_max(pos2(-1e38, 0.0), pos2(1e38, 10.0));
        assert!(nine_slice(huge, [64, 64], Insets::new(8, 8, 8, 8), (1.0, 1.0), 1, 2.0, EdgeMode::Tile).is_empty());
        assert!(tiles(huge, [64, 64], 1, 2.0).is_empty());
    }

    #[test]
    fn skin_author_sanitizes_and_round_trips() {
        let mut skin = Skin::new();
        assert_eq!(skin.author(), None);

        skin.set_author(Some("  Certified Unlucky\nsecond line  "));
        assert_eq!(skin.author().as_deref(), Some("Certified Unlucky"));

        let long = "a".repeat(MAX_SKIN_AUTHOR + 15);
        skin.set_author(Some(&long));
        assert_eq!(skin.author().as_deref().map(|s| s.chars().count()), Some(MAX_SKIN_AUTHOR));

        let json = serde_json::to_string(&Value::Object(skin.0.clone())).unwrap();
        let parsed = match serde_json::from_str::<Value>(&json).unwrap() {
            Value::Object(m) => Skin(m),
            _ => unreachable!(),
        };
        assert_eq!(parsed.author(), skin.author());

        skin.set_author(Some("   \n  "));
        assert_eq!(skin.author(), None);
        assert!(!skin.0.contains_key("author"));
    }
}
