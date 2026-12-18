//! Code-mod API 0.3 Pillar 6 (Phase 3F) domain types, validation, budgets,
//! and host-bridge traits: Full Interactive UI Framework (`ui-menus` / `ui.menus`).

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::validate_asset_path;
use crate::phase2b1::{Rgba, TextAlign};
use crate::ScopeEvent;

/// Hard per-mod and global quotas for interactive UI panels & 3D previews.
pub const MAX_UI_PANELS_PER_MOD: usize = 8;
pub const MAX_GLOBAL_UI_PANELS: usize = 16;
pub const MAX_WIDGETS_PER_PANEL: usize = 128;
pub const MAX_PREVIEW_3D_PER_PANEL: usize = 2;
pub const MAX_GLOBAL_PREVIEW_3D: usize = 4;

pub const MAX_KEY_BYTES: usize = 64;
pub const MAX_TITLE_BYTES: usize = 128;
pub const MAX_LABEL_TEXT_BYTES: usize = 512;
pub const MAX_CONTROL_LABEL_BYTES: usize = 128;
pub const MAX_BADGE_BYTES: usize = 32;
pub const MAX_TEXT_INPUT_BYTES: usize = 256;
pub const MAX_TABS: usize = 8;
pub const MAX_LIST_ITEMS: usize = 128;
pub const MAX_GRID_COLS: u32 = 10;
pub const MAX_GRID_ROWS: u32 = 8;
pub const MAX_GRID_COLUMNS_LAYOUT: u32 = 12;

pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 48.0;
pub const MIN_SCROLL_HEIGHT_PX: f32 = 64.0;
pub const MAX_SCROLL_HEIGHT_PX: f32 = 600.0;
pub const MIN_PREVIEW_PX: u32 = 64;
pub const MAX_PREVIEW_PX: u32 = 512;
pub const MIN_PREVIEW_ZOOM: f32 = 0.2;
pub const MAX_PREVIEW_ZOOM: f32 = 10.0;
pub const MIN_AUTO_SPIN_DEG: f32 = -360.0;
pub const MAX_AUTO_SPIN_DEG: f32 = 360.0;

/// Layout mode for a UI panel's body container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UiLayoutMode {
    FlexColumn,
    FlexRow,
    Grid,
}

/// Specification for creating an interactive UI panel.
#[derive(Clone, Debug, PartialEq)]
pub struct UiPanelSpec {
    pub panel_key: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub modal: bool,
    pub layout: UiLayoutMode,
    pub grid_columns: u32,
    pub bg_color: Rgba,
    pub border_color: Rgba,
    pub accent_color: Rgba,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiLabelSpec {
    pub text: String,
    pub font_size: f32,
    pub color: Rgba,
    pub align: TextAlign,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiTabsSpec {
    pub labels: Vec<String>,
    pub active_index: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiButtonSpec {
    pub label: String,
    pub enabled: bool,
    pub accent: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiSliderSpec {
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiToggleSpec {
    pub label: String,
    pub checked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiTextInputSpec {
    pub label: String,
    pub placeholder: String,
    pub text: String,
    pub max_len: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiListItem {
    pub id: String,
    pub label: String,
    pub sublabel: Option<String>,
    pub badge: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiScrollListSpec {
    pub items: Vec<UiListItem>,
    pub selected_id: Option<String>,
    pub max_height_px: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiGridSlot {
    pub index: u32,
    pub item_id: String,
    pub label: String,
    pub count: u32,
    pub icon_path: Option<String>,
    pub tint: Option<Rgba>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiInventoryGridSpec {
    pub cols: u32,
    pub rows: u32,
    pub slots: Vec<UiGridSlot>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiPreview3dSpec {
    pub asset_path: String,
    pub width_px: u32,
    pub height_px: u32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub zoom: f32,
    pub auto_spin_deg_per_sec: f32,
    pub bg_color: Rgba,
}

/// Maximum length of the optional framing query on a `preview-3d` asset path.
pub const MAX_PREVIEW_FRAMING_QUERY_BYTES: usize = 512;

/// Optional camera framing for a `preview-3d` widget.
///
/// Carried as a query suffix on the widget's `asset_path` so the compiled Luau script host and
/// existing wasm components keep working unchanged (no WIT record change):
/// `assets/meshes/car.glb?focus_node=trunk&focus_offset=0,0.1,0&distance=1.4&fov_deg=40`
/// or `...?first_person=1&eye_node=seat_driver&eye_offset=0,0.65,0&focus_node=dash_bobble`.
///
/// Every field is optional; the default (no query) keeps the whole-vehicle turntable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewFraming {
    /// glTF node whose world position the camera orbits/frames instead of the bounds centre.
    pub focus_node: Option<String>,
    /// Model-local metres added to the focus point.
    pub focus_offset: [f32; 3],
    /// Orbit distance in model metres; overrides the zoom-derived distance.
    pub distance: Option<f32>,
    /// Vertical field of view in degrees.
    pub fov_deg: Option<f32>,
    /// Place the camera at `eye_node` (+ `eye_offset`) looking at `focus_node`; no turntable.
    pub first_person: bool,
    pub eye_node: Option<String>,
    /// Model-local metres added to the eye point.
    pub eye_offset: [f32; 3],
    /// Engine handle token of a live vehicle the framing applies to (`vehicle=<token>`, the
    /// number `mod_scope.token(handle)` returns for a Phase 2D vehicle or a mesh-instance
    /// bike). When set the engine draws no separate model: the player's game camera moves to
    /// frame that live vehicle, showing its real paint, dents and parts.
    pub vehicle: Option<u64>,
}

impl PreviewFraming {
    /// True when no framing field is set (legacy whole-model turntable).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn parse_framing_node(key: &str, value: &str) -> Result<String, String> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(format!("preview-3d {key} must be 1..=64 chars of [A-Za-z0-9_.-]"));
    }
    Ok(value.to_owned())
}

fn parse_framing_vec3(key: &str, value: &str) -> Result<[f32; 3], String> {
    let mut out = [0.0_f32; 3];
    let mut n = 0;
    for part in value.split(',') {
        if n >= 3 {
            return Err(format!("preview-3d {key} must be x,y,z"));
        }
        let v: f32 = part
            .trim()
            .parse()
            .map_err(|_| format!("preview-3d {key} must be x,y,z numbers"))?;
        if !v.is_finite() || v.abs() > 100.0 {
            return Err(format!("preview-3d {key} components must be finite within +/-100"));
        }
        out[n] = v;
        n += 1;
    }
    if n != 3 {
        return Err(format!("preview-3d {key} must be x,y,z"));
    }
    Ok(out)
}

/// Split a `preview-3d` asset path into the real glTF path and its optional framing query.
pub fn split_preview_asset_path(raw: &str) -> Result<(&str, PreviewFraming), String> {
    let Some((path, query)) = raw.split_once('?') else {
        return Ok((raw, PreviewFraming::default()));
    };
    if query.len() > MAX_PREVIEW_FRAMING_QUERY_BYTES {
        return Err(format!(
            "preview-3d framing query must be at most {MAX_PREVIEW_FRAMING_QUERY_BYTES} bytes"
        ));
    }
    let mut f = PreviewFraming::default();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| format!("preview-3d framing entry {pair:?} must be key=value"))?;
        match key {
            "focus_node" => f.focus_node = Some(parse_framing_node(key, value)?),
            "eye_node" => f.eye_node = Some(parse_framing_node(key, value)?),
            "focus_offset" => f.focus_offset = parse_framing_vec3(key, value)?,
            "eye_offset" => f.eye_offset = parse_framing_vec3(key, value)?,
            "distance" => {
                let d: f32 = value
                    .parse()
                    .map_err(|_| "preview-3d distance must be a number".to_owned())?;
                if !d.is_finite() || !(0.05..=50.0).contains(&d) {
                    return Err("preview-3d distance must be finite in 0.05..=50 m".into());
                }
                f.distance = Some(d);
            }
            "fov_deg" => {
                let d: f32 = value
                    .parse()
                    .map_err(|_| "preview-3d fov_deg must be a number".to_owned())?;
                if !d.is_finite() || !(10.0..=120.0).contains(&d) {
                    return Err("preview-3d fov_deg must be finite in 10..=120".into());
                }
                f.fov_deg = Some(d);
            }
            "vehicle" => {
                let tok: u64 = value
                    .parse()
                    .ok()
                    .filter(|t| *t != 0 && value.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or_else(|| "preview-3d vehicle must be a non-zero handle token".to_owned())?;
                f.vehicle = Some(tok);
            }
            "first_person" => {
                f.first_person = match value {
                    "1" | "true" => true,
                    "0" | "false" => false,
                    _ => return Err("preview-3d first_person must be 0/1/true/false".into()),
                };
            }
            other => return Err(format!("unknown preview-3d framing key {other:?}")),
        }
    }
    Ok((path, f))
}

/// Retained widget kind.
#[derive(Clone, Debug, PartialEq)]
pub enum UiWidgetKind {
    Label(UiLabelSpec),
    Tabs(UiTabsSpec),
    Button(UiButtonSpec),
    Slider(UiSliderSpec),
    Toggle(UiToggleSpec),
    TextInput(UiTextInputSpec),
    ScrollList(UiScrollListSpec),
    InventoryGrid(UiInventoryGridSpec),
    Preview3d(UiPreview3dSpec),
}

impl UiWidgetKind {
    pub fn is_preview_3d(&self) -> bool {
        matches!(self, Self::Preview3d(_))
    }
}

/// Full retained widget descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct UiWidgetSpec {
    pub widget_id: String,
    pub kind: UiWidgetKind,
    pub parent_tab: Option<u32>,
    pub order: i32,
    pub grid_span: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiPreviewAngles {
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub zoom: f32,
}

/// Fast live widget value update payload.
#[derive(Clone, Debug, PartialEq)]
pub enum UiWidgetValue {
    Text(String),
    Slider(f32),
    Toggle(bool),
    ActiveTab(u32),
    ListSelection(Option<String>),
    GridSlots(Vec<UiGridSlot>),
    PreviewAngles(UiPreviewAngles),
}

/// Event kind emitted by interactive UI panels into `events-v03::ui-menu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UiMenuEventKind {
    Clicked,
    TabChanged,
    SliderChanged,
    ToggleChanged,
    TextChanged,
    TextSubmitted,
    ListSelected,
    GridDropped,
    PanelClosed,
}

/// Interactive UI menu event routed strictly to the owning mod.
#[derive(Clone, Debug, PartialEq)]
pub struct UiMenuEvent {
    pub target_mod_id: String,
    pub panel_token: u64,
    pub panel_key: String,
    pub widget_id: String,
    pub kind: UiMenuEventKind,
    pub int_value: i32,
    pub float_value: f32,
    pub text_value: String,
    pub from_slot: u32,
    pub to_slot: u32,
}

/// Committed Phase 3F command emitted by a guest call transaction.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3fCommand {
    CreatePanel {
        token: HandleToken,
        spec: UiPanelSpec,
    },
    SetPanelVisible {
        token: HandleToken,
        visible: bool,
    },
    UpsertWidget {
        token: HandleToken,
        widget: UiWidgetSpec,
    },
    RemoveWidget {
        token: HandleToken,
        widget_id: String,
    },
    SetWidgetValue {
        token: HandleToken,
        widget_id: String,
        value: UiWidgetValue,
    },
    DestroyPanel {
        token: HandleToken,
    },
}

/// Action delivered to [`Phase3fHost`] in exact chronological order.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3fAction {
    Command {
        owner: OwnerScope,
        command: Phase3fCommand,
    },
    Scope(ScopeEvent),
}

/// Host bridge for Phase 3F (`ui-menus`).
pub trait Phase3fHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase3fAction]);

    /// Number of currently retained widgets on `panel` owned by `owner`.
    fn panel_widget_count(&self, _owner: &OwnerScope, _token: HandleToken) -> usize {
        0
    }

    /// Whether `panel` currently retains a widget with `widget_id`, and whether it is a `Preview3d`.
    fn panel_widget_info(&self, _owner: &OwnerScope, _token: HandleToken, _widget_id: &str) -> Option<bool> {
        None
    }

    /// Number of `Preview3d` widgets currently on `panel`.
    fn panel_preview_count(&self, _owner: &OwnerScope, _token: HandleToken) -> usize {
        0
    }

    /// Total number of `Preview3d` widgets across all panels globally.
    fn global_preview_count(&self) -> usize {
        0
    }

    /// Drain queued `UiMenuEvent`s produced by engine UI interactions.
    fn drain_events(&self) -> Vec<UiMenuEvent> {
        Vec::new()
    }

    /// Drain panel handles reported as finished/destroyed on the engine side.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// Strict validation helpers
// ---------------------------------------------------------------------------

pub fn validate_key(label: &str, value: &str) -> Result<String, String> {
    if value.is_empty() || value.len() > MAX_KEY_BYTES {
        return Err(format!(
            "{label} must be 1..={MAX_KEY_BYTES} ASCII bytes (got {})",
            value.len()
        ));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_graphic() && !b.is_ascii_whitespace())
    {
        return Err(format!(
            "{label} must contain only printable non-whitespace ASCII characters"
        ));
    }
    Ok(value.to_owned())
}

pub fn validate_text(label: &str, value: &str, max_bytes: usize, allow_empty: bool, allow_newlines: bool) -> Result<String, String> {
    if !allow_empty && value.trim().is_empty() {
        return Err(format!("{label} cannot be empty"));
    }
    if value.len() > max_bytes {
        return Err(format!(
            "{label} exceeds maximum {max_bytes} bytes (got {})",
            value.len()
        ));
    }
    for ch in value.chars() {
        if ch.is_control() && !(allow_newlines && (ch == '\n' || ch == '\t')) {
            return Err(format!("{label} cannot contain control characters"));
        }
    }
    Ok(value.to_owned())
}

pub fn validate_rgba(label: &str, c: Rgba) -> Result<Rgba, String> {
    for (name, v) in [("r", c.r), ("g", c.g), ("b", c.b), ("a", c.a)] {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(format!("{label}.{name} must be finite in 0.0..=1.0"));
        }
    }
    Ok(c)
}

pub fn validate_panel_spec(spec: &UiPanelSpec) -> Result<UiPanelSpec, String> {
    let panel_key = validate_key("panel-key", &spec.panel_key)?;
    let title = validate_text("title", &spec.title, MAX_TITLE_BYTES, true, false)?;
    for (name, v) in [("x", spec.x), ("y", spec.y), ("w", spec.w), ("h", spec.h)] {
        if !v.is_finite() {
            return Err(format!("panel {name} must be finite"));
        }
    }
    if spec.w <= 0.0 || spec.h <= 0.0 {
        return Err("panel width and height must be positive".into());
    }
    if spec.x < -0.5 || spec.x > 1.0 || spec.y < -0.5 || spec.y > 1.0 {
        return Err("panel x/y must be within -0.5..=1.0".into());
    }
    let w = spec.w.clamp(0.05, 1.0);
    let h = spec.h.clamp(0.05, 1.0);
    let x = spec.x.clamp(0.0, (1.0 - w).max(0.0));
    let y = spec.y.clamp(0.0, (1.0 - h).max(0.0));
    let grid_columns = spec.grid_columns.clamp(1, MAX_GRID_COLUMNS_LAYOUT);
    let bg_color = validate_rgba("bg-color", spec.bg_color)?;
    let border_color = validate_rgba("border-color", spec.border_color)?;
    let accent_color = validate_rgba("accent-color", spec.accent_color)?;
    Ok(UiPanelSpec {
        panel_key,
        title,
        x,
        y,
        w,
        h,
        modal: spec.modal,
        layout: spec.layout,
        grid_columns,
        bg_color,
        border_color,
        accent_color,
        visible: spec.visible,
    })
}

pub fn validate_grid_slot(slot: &UiGridSlot, max_slots: Option<u32>) -> Result<UiGridSlot, String> {
    if let Some(cap) = max_slots {
        if slot.index >= cap {
            return Err(format!(
                "grid slot index {} out of bounds (grid has {} slots)",
                slot.index, cap
            ));
        }
    } else if slot.index >= MAX_GRID_COLS * MAX_GRID_ROWS {
        return Err(format!(
            "grid slot index {} exceeds maximum {}",
            slot.index,
            MAX_GRID_COLS * MAX_GRID_ROWS - 1
        ));
    }
    let item_id = validate_key("slot.item-id", &slot.item_id)?;
    let label = validate_text("slot.label", &slot.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
    let icon_path = match &slot.icon_path {
        Some(p) => {
            validate_asset_path(p, &[".png", ".dds"], false, "slot.icon-path")?;
            Some(p.clone())
        }
        None => None,
    };
    let tint = match slot.tint {
        Some(c) => Some(validate_rgba("slot.tint", c)?),
        None => None,
    };
    Ok(UiGridSlot {
        index: slot.index,
        item_id,
        label,
        count: slot.count,
        icon_path,
        tint,
    })
}

pub fn validate_widget_spec(spec: &UiWidgetSpec) -> Result<UiWidgetSpec, String> {
    let widget_id = validate_key("widget-id", &spec.widget_id)?;
    let grid_span = spec.grid_span.clamp(1, MAX_GRID_COLUMNS_LAYOUT);
    let kind = match &spec.kind {
        UiWidgetKind::Label(l) => {
            let text = validate_text("label.text", &l.text, MAX_LABEL_TEXT_BYTES, true, true)?;
            if !l.font_size.is_finite() || !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&l.font_size) {
                return Err(format!(
                    "label.font-size must be finite in {MIN_FONT_SIZE}..={MAX_FONT_SIZE}"
                ));
            }
            let color = validate_rgba("label.color", l.color)?;
            UiWidgetKind::Label(UiLabelSpec {
                text,
                font_size: l.font_size,
                color,
                align: l.align,
            })
        }
        UiWidgetKind::Tabs(t) => {
            if t.labels.is_empty() || t.labels.len() > MAX_TABS {
                return Err(format!(
                    "tabs.labels must have 1..={MAX_TABS} items (got {})",
                    t.labels.len()
                ));
            }
            let mut labels = Vec::with_capacity(t.labels.len());
            for lbl in &t.labels {
                labels.push(validate_text("tabs.label", lbl, MAX_KEY_BYTES, false, false)?);
            }
            let active_index = t.active_index.min((labels.len() - 1) as u32);
            UiWidgetKind::Tabs(UiTabsSpec {
                labels,
                active_index,
            })
        }
        UiWidgetKind::Button(b) => {
            let label = validate_text("button.label", &b.label, MAX_CONTROL_LABEL_BYTES, false, false)?;
            UiWidgetKind::Button(UiButtonSpec {
                label,
                enabled: b.enabled,
                accent: b.accent,
            })
        }
        UiWidgetKind::Slider(s) => {
            let label = validate_text("slider.label", &s.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
            for (name, v) in [("min", s.min), ("max", s.max), ("step", s.step), ("value", s.value)] {
                if !v.is_finite() {
                    return Err(format!("slider.{name} must be finite"));
                }
            }
            if s.max <= s.min {
                return Err("slider.max must be strictly greater than slider.min".into());
            }
            if s.step < 0.0 {
                return Err("slider.step cannot be negative".into());
            }
            let value = s.value.clamp(s.min, s.max);
            UiWidgetKind::Slider(UiSliderSpec {
                label,
                min: s.min,
                max: s.max,
                step: s.step,
                value,
            })
        }
        UiWidgetKind::Toggle(t) => {
            let label = validate_text("toggle.label", &t.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
            UiWidgetKind::Toggle(UiToggleSpec {
                label,
                checked: t.checked,
            })
        }
        UiWidgetKind::TextInput(ti) => {
            let label = validate_text("text-input.label", &ti.label, MAX_CONTROL_LABEL_BYTES, true, false)?;
            let placeholder = validate_text(
                "text-input.placeholder",
                &ti.placeholder,
                MAX_CONTROL_LABEL_BYTES,
                true,
                false,
            )?;
            let max_len = ti.max_len.clamp(1, MAX_TEXT_INPUT_BYTES as u32);
            let text = validate_text("text-input.text", &ti.text, max_len as usize, true, false)?;
            UiWidgetKind::TextInput(UiTextInputSpec {
                label,
                placeholder,
                text,
                max_len,
            })
        }
        UiWidgetKind::ScrollList(sl) => {
            if sl.items.len() > MAX_LIST_ITEMS {
                return Err(format!(
                    "scroll-list.items exceeds maximum {MAX_LIST_ITEMS} (got {})",
                    sl.items.len()
                ));
            }
            if !sl.max_height_px.is_finite()
                || !(MIN_SCROLL_HEIGHT_PX..=MAX_SCROLL_HEIGHT_PX).contains(&sl.max_height_px)
            {
                return Err(format!(
                    "scroll-list.max-height-px must be finite in {MIN_SCROLL_HEIGHT_PX}..={MAX_SCROLL_HEIGHT_PX}"
                ));
            }
            let mut items = Vec::with_capacity(sl.items.len());
            for item in &sl.items {
                let id = validate_key("list-item.id", &item.id)?;
                let label = validate_text("list-item.label", &item.label, MAX_CONTROL_LABEL_BYTES, false, false)?;
                let sublabel = match &item.sublabel {
                    Some(s) => Some(validate_text("list-item.sublabel", s, MAX_CONTROL_LABEL_BYTES, true, false)?),
                    None => None,
                };
                let badge = match &item.badge {
                    Some(b) => Some(validate_text("list-item.badge", b, MAX_BADGE_BYTES, true, false)?),
                    None => None,
                };
                items.push(UiListItem {
                    id,
                    label,
                    sublabel,
                    badge,
                });
            }
            let selected_id = match &sl.selected_id {
                Some(id) => Some(validate_key("scroll-list.selected-id", id)?),
                None => None,
            };
            UiWidgetKind::ScrollList(UiScrollListSpec {
                items,
                selected_id,
                max_height_px: sl.max_height_px,
            })
        }
        UiWidgetKind::InventoryGrid(g) => {
            if !(1..=MAX_GRID_COLS).contains(&g.cols) {
                return Err(format!("inventory-grid.cols must be in 1..={MAX_GRID_COLS}"));
            }
            if !(1..=MAX_GRID_ROWS).contains(&g.rows) {
                return Err(format!("inventory-grid.rows must be in 1..={MAX_GRID_ROWS}"));
            }
            let total = g.cols * g.rows;
            if g.slots.len() > total as usize {
                return Err(format!(
                    "inventory-grid.slots ({}) exceeds grid capacity ({total})",
                    g.slots.len()
                ));
            }
            let mut slots = Vec::with_capacity(g.slots.len());
            for slot in &g.slots {
                slots.push(validate_grid_slot(slot, Some(total))?);
            }
            UiWidgetKind::InventoryGrid(UiInventoryGridSpec {
                cols: g.cols,
                rows: g.rows,
                slots,
            })
        }
        UiWidgetKind::Preview3d(p) => {
            let (base_path, _framing) = split_preview_asset_path(&p.asset_path)?;
            validate_asset_path(base_path, &[".glb", ".gltf"], false, "preview-3d.asset-path")?;
            if !(MIN_PREVIEW_PX..=MAX_PREVIEW_PX).contains(&p.width_px)
                || !(MIN_PREVIEW_PX..=MAX_PREVIEW_PX).contains(&p.height_px)
            {
                return Err(format!(
                    "preview-3d dimensions must be in {MIN_PREVIEW_PX}..={MAX_PREVIEW_PX} px"
                ));
            }
            if !p.yaw_deg.is_finite() || !p.pitch_deg.is_finite() {
                return Err("preview-3d yaw-deg and pitch-deg must be finite".into());
            }
            if !p.zoom.is_finite() || !(MIN_PREVIEW_ZOOM..=MAX_PREVIEW_ZOOM).contains(&p.zoom) {
                return Err(format!(
                    "preview-3d.zoom must be finite in {MIN_PREVIEW_ZOOM}..={MAX_PREVIEW_ZOOM}"
                ));
            }
            if !p.auto_spin_deg_per_sec.is_finite()
                || !(MIN_AUTO_SPIN_DEG..=MAX_AUTO_SPIN_DEG).contains(&p.auto_spin_deg_per_sec)
            {
                return Err(format!(
                    "preview-3d.auto-spin-deg-per-sec must be finite in {MIN_AUTO_SPIN_DEG}..={MAX_AUTO_SPIN_DEG}"
                ));
            }
            let bg_color = validate_rgba("preview-3d.bg-color", p.bg_color)?;
            UiWidgetKind::Preview3d(UiPreview3dSpec {
                asset_path: p.asset_path.clone(),
                width_px: p.width_px,
                height_px: p.height_px,
                yaw_deg: p.yaw_deg,
                pitch_deg: p.pitch_deg.clamp(-85.0, 85.0),
                zoom: p.zoom,
                auto_spin_deg_per_sec: p.auto_spin_deg_per_sec,
                bg_color,
            })
        }
    };
    Ok(UiWidgetSpec {
        widget_id,
        kind,
        parent_tab: spec.parent_tab,
        order: spec.order,
        grid_span,
    })
}

pub fn validate_widget_value(value: &UiWidgetValue) -> Result<UiWidgetValue, String> {
    match value {
        UiWidgetValue::Text(s) => Ok(UiWidgetValue::Text(validate_text(
            "value.text",
            s,
            MAX_LABEL_TEXT_BYTES,
            true,
            true,
        )?)),
        UiWidgetValue::Slider(v) => {
            if !v.is_finite() {
                return Err("value.slider must be finite".into());
            }
            Ok(UiWidgetValue::Slider(*v))
        }
        UiWidgetValue::Toggle(b) => Ok(UiWidgetValue::Toggle(*b)),
        UiWidgetValue::ActiveTab(idx) => {
            if (*idx as usize) >= MAX_TABS {
                return Err(format!("value.active-tab must be < {MAX_TABS}"));
            }
            Ok(UiWidgetValue::ActiveTab(*idx))
        }
        UiWidgetValue::ListSelection(sel) => match sel {
            Some(id) => Ok(UiWidgetValue::ListSelection(Some(validate_key(
                "value.list-selection",
                id,
            )?))),
            None => Ok(UiWidgetValue::ListSelection(None)),
        },
        UiWidgetValue::GridSlots(slots) => {
            if slots.len() > (MAX_GRID_COLS * MAX_GRID_ROWS) as usize {
                return Err(format!(
                    "value.grid-slots exceeds max {}",
                    MAX_GRID_COLS * MAX_GRID_ROWS
                ));
            }
            let mut out = Vec::with_capacity(slots.len());
            for slot in slots {
                out.push(validate_grid_slot(slot, None)?);
            }
            Ok(UiWidgetValue::GridSlots(out))
        }
        UiWidgetValue::PreviewAngles(a) => {
            if !a.yaw_deg.is_finite() || !a.pitch_deg.is_finite() {
                return Err("preview-angles yaw-deg and pitch-deg must be finite".into());
            }
            if !a.zoom.is_finite() || !(MIN_PREVIEW_ZOOM..=MAX_PREVIEW_ZOOM).contains(&a.zoom) {
                return Err(format!(
                    "preview-angles.zoom must be finite in {MIN_PREVIEW_ZOOM}..={MAX_PREVIEW_ZOOM}"
                ));
            }
            Ok(UiWidgetValue::PreviewAngles(UiPreviewAngles {
                yaw_deg: a.yaw_deg,
                pitch_deg: a.pitch_deg.clamp(-85.0, 85.0),
                zoom: a.zoom,
            }))
        }
    }
}

#[cfg(test)]
mod preview_framing_tests {
    use super::*;

    #[test]
    fn plain_path_has_default_framing() {
        let (p, f) = split_preview_asset_path("assets/meshes/moto.glb").unwrap();
        assert_eq!(p, "assets/meshes/moto.glb");
        assert!(f.is_default());
    }

    #[test]
    fn full_query_parses() {
        let (p, f) = split_preview_asset_path(
            "assets/meshes/car.glb?focus_node=dash_bobble&focus_offset=0,0.1,0&distance=1.4&fov_deg=40\
             &first_person=1&eye_node=seat_driver&eye_offset=0,0.65,0",
        )
        .unwrap();
        assert_eq!(p, "assets/meshes/car.glb");
        assert_eq!(f.focus_node.as_deref(), Some("dash_bobble"));
        assert_eq!(f.focus_offset, [0.0, 0.1, 0.0]);
        assert_eq!(f.distance, Some(1.4));
        assert_eq!(f.fov_deg, Some(40.0));
        assert!(f.first_person);
        assert_eq!(f.eye_node.as_deref(), Some("seat_driver"));
        assert_eq!(f.eye_offset, [0.0, 0.65, 0.0]);
    }

    #[test]
    fn vehicle_handle_parses_alongside_framing() {
        let (p, f) = split_preview_asset_path(
            "assets/meshes/truck.glb?focus_node=trunk&distance=2.6&vehicle=42",
        )
        .unwrap();
        assert_eq!(p, "assets/meshes/truck.glb");
        assert_eq!(f.vehicle, Some(42));
        assert_eq!(f.focus_node.as_deref(), Some("trunk"));
        assert!(!f.is_default());
        let (_, only) = split_preview_asset_path("assets/meshes/moto.glb?vehicle=7").unwrap();
        assert_eq!(only.vehicle, Some(7));
        assert!(only.focus_node.is_none() && !only.first_person);
        for bad in [
            "assets/a.glb?vehicle=0",
            "assets/a.glb?vehicle=-3",
            "assets/a.glb?vehicle=1.5",
            "assets/a.glb?vehicle=+4",
            "assets/a.glb?vehicle=abc",
            "assets/a.glb?vehicle=",
        ] {
            assert!(split_preview_asset_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn bad_framing_is_rejected() {
        for bad in [
            "assets/a.glb?bogus=1",
            "assets/a.glb?focus_node=",
            "assets/a.glb?focus_node=a/b",
            "assets/a.glb?focus_offset=1,2",
            "assets/a.glb?focus_offset=1,2,nan",
            "assets/a.glb?distance=0",
            "assets/a.glb?fov_deg=500",
            "assets/a.glb?first_person=maybe",
            "assets/a.glb?distance",
        ] {
            assert!(split_preview_asset_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn widget_validation_accepts_framed_path_and_rejects_bad_base() {
        let mk = |path: &str| UiWidgetSpec {
            widget_id: "p".into(),
            kind: UiWidgetKind::Preview3d(UiPreview3dSpec {
                asset_path: path.into(),
                width_px: 256,
                height_px: 256,
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                zoom: 1.0,
                auto_spin_deg_per_sec: 0.0,
                bg_color: Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
            }),
            parent_tab: None,
            order: 0,
            grid_span: 1,
        };
        let ok = validate_widget_spec(&mk("assets/meshes/x.glb?focus_node=trunk")).unwrap();
        let UiWidgetKind::Preview3d(p) = ok.kind else { panic!() };
        assert_eq!(p.asset_path, "assets/meshes/x.glb?focus_node=trunk");
        assert!(validate_widget_spec(&mk("../x.glb?focus_node=trunk")).is_err());
        assert!(validate_widget_spec(&mk("assets/meshes/x.glb?nope=1")).is_err());
    }
}
