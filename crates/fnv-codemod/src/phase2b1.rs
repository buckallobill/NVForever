//! Engine-independent API 0.2 Phase 2B.1 types, validation, and host bridge:
//! `hud-overlay` (`ui.overlay`) and `combat-pipeline` (`combat.write`).
//!
//! All guest inputs are validated before any registry mutation or engine
//! command is staged. Committed commands and scope events are delivered in
//! exact chronological order to [`Phase2b1Host`] on transaction commit, and
//! rolled back on trap or error.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::{
    validate_asset_path, validate_nonzero_vec3, validate_positive_max, validate_range,
    validate_vec3,
};
use crate::runtime::ScopeEvent;
use std::sync::{Arc, Mutex, PoisonError};

// ---------------------------------------------------------------------------
// Bounds & Quotas
// ---------------------------------------------------------------------------

pub const MAX_HUD_TEXT_BYTES: usize = 512;
pub const MAX_RADIAL_ID_BYTES: usize = 64;
pub const MAX_RADIAL_LABEL_BYTES: usize = 128;
pub const MIN_HUD_FONT_SIZE: f32 = 8.0;
pub const MAX_HUD_FONT_SIZE: f32 = 96.0;
pub const MAX_HUD_BORDER_WIDTH: f32 = 32.0;
pub const MAX_HUD_TTL_SECS: f32 = 3600.0;
pub const MAX_HUD_Z_ORDER: i32 = 10_000;
pub const MIN_HUD_Z_ORDER: i32 = -10_000;
pub const MIN_RADIAL_ENTRIES: usize = 2;
pub const MAX_RADIAL_ENTRIES: usize = 12;
pub const MAX_HUD_ELEMENTS_PER_MOD: usize = 128;

pub const MIN_DAMAGE_SCALE: f32 = 0.0;
pub const MAX_DAMAGE_SCALE: f32 = 10.0;
pub const MIN_DAMAGE_FLAT_DELTA: f32 = -10_000.0;
pub const MAX_DAMAGE_FLAT_DELTA: f32 = 10_000.0;
pub const MAX_DAMAGE_REFLECT: f32 = 10_000.0;

pub const MIN_PROJECTILE_SPEED: f32 = 1.0;
pub const MAX_PROJECTILE_SPEED: f32 = 20_000.0;
pub const MIN_PROJECTILE_GRAVITY: f32 = -5.0;
pub const MAX_PROJECTILE_GRAVITY: f32 = 5.0;
pub const MAX_HOMING_TURN_RATE: f32 = 20.0;
pub const MAX_PROJECTILE_BOUNCES: u8 = 16;
pub const MAX_PROJECTILE_DAMAGE: f32 = 10_000.0;
pub const MAX_PROJECTILE_IMPACT_RADIUS: f32 = 2_000.0;
pub const MIN_PROJECTILE_LIFETIME_SECS: f32 = 0.05;
pub const MAX_PROJECTILE_LIFETIME_SECS: f32 = 60.0;
pub const MAX_PROJECTILES_PER_MOD: usize = 64;
/// Most damage one `player-melee.strike` blow may deal [design].
pub const MAX_MELEE_STRIKE_DAMAGE: f32 = 10_000.0;
/// Longest reach a `player-melee.strike` may ask for, in game units [design].
pub const MAX_MELEE_STRIKE_REACH: f32 = 1_000.0;
/// Most `player-melee.strike` calls one mod may queue between two combat steps [design].
pub const MAX_MELEE_STRIKES_PER_STEP: usize = 4;
/// Most `player-melee.strike` blows of one mod that wait on their `delay` at a time, so
/// that they cannot be saved up to land together [design].
pub const MAX_MELEE_STRIKES_WAITING: usize = 16;
/// Longest wait a `player-melee.strike` may ask for before its blow lands, seconds [design].
pub const MAX_MELEE_STRIKE_DELAY: f32 = 2.0;
/// `viewmodel.play-motion` limits [design]: keys, the last key's time (s), how far the
/// arms may move (game units), how far they may turn (degrees, each axis), the settle (s),
/// and how many of one mod's motions play at once.
pub const MAX_VIEW_MOTION_KEYS: usize = 16;
pub const MAX_VIEW_MOTION_SECONDS: f32 = 5.0;
pub const MAX_VIEW_MOTION_OFFSET: f32 = 64.0;
pub const MAX_VIEW_MOTION_TURN_DEG: f32 = 90.0;
pub const MAX_VIEW_MOTION_SETTLE: f32 = 2.0;
pub const MAX_VIEW_MOTIONS_PER_MOD: usize = 4;
/// `ai-pursuit.set-approach`: the widest ring, game units (#8668).
pub const MAX_APPROACH_RING: f32 = 1000.0;
/// `player-barrier`: walls per mod, the longest wall and key (#8670).
pub const MAX_PLAYER_WALLS_PER_MOD: usize = 256;
pub const MAX_PLAYER_WALL_LENGTH: f32 = 2000.0;
pub const MAX_PLAYER_WALL_KEY: usize = 64;

// ---------------------------------------------------------------------------
// Domain Types — `hud-overlay`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenPoint {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub on_screen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudRectSpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub fill: Rgba,
    pub border_width: f32,
    pub border_color: Rgba,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudBarSpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub value: f32,
    pub fill: Rgba,
    pub bg: Rgba,
    pub border_color: Rgba,
    pub label: Option<String>,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudTextSpec {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub font_size: f32,
    pub color: Rgba,
    pub align: TextAlign,
    pub shadow: bool,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudIconSpec {
    pub asset: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub tint: Rgba,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadialEntry {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub color: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadialMenuSpec {
    pub center_x: f32,
    pub center_y: f32,
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub entries: Vec<RadialEntry>,
    pub z_order: i32,
}

// ---------------------------------------------------------------------------
// Domain Types — `combat-pipeline`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DamageKind {
    Ballistic,
    Melee,
    Explosion,
    Projectile,
    Fall,
    Trap,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreDamageEvent {
    pub attacker: Option<u32>,
    pub target: u32,
    pub base_damage: f32,
    pub weapon: Option<u32>,
    pub damage_kind: DamageKind,
    pub is_critical: bool,
    pub is_headshot: bool,
    pub hit_pos: Option<[f32; 3]>,
    pub blast_center: Option<[f32; 3]>,
    pub source_pos: Option<[f32; 3]>,
    pub victim_pos: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageDecision {
    pub scale: f32,
    pub flat_delta: f32,
    pub cancel: bool,
    pub reflect_to_attacker: f32,
}

impl Default for DamageDecision {
    fn default() -> Self {
        Self::PASS_THROUGH
    }
}

impl DamageDecision {
    pub const PASS_THROUGH: Self = Self {
        scale: 1.0,
        flat_delta: 0.0,
        cancel: false,
        reflect_to_attacker: 0.0,
    };

    /// Sanitize untrusted guest values into finite, clamped bounds.
    pub fn sanitized(self) -> Self {
        let scale = if self.scale.is_finite() {
            self.scale.clamp(MIN_DAMAGE_SCALE, MAX_DAMAGE_SCALE)
        } else {
            1.0
        };
        let flat_delta = if self.flat_delta.is_finite() {
            self.flat_delta
                .clamp(MIN_DAMAGE_FLAT_DELTA, MAX_DAMAGE_FLAT_DELTA)
        } else {
            0.0
        };
        let reflect_to_attacker = if self.reflect_to_attacker.is_finite() {
            self.reflect_to_attacker.clamp(0.0, MAX_DAMAGE_REFLECT)
        } else {
            0.0
        };
        Self {
            scale,
            flat_delta,
            cancel: self.cancel,
            reflect_to_attacker,
        }
    }
}

/// Deterministic folded outcome across all subscribed `on-pre-damage` mods.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldedDamageDecision {
    pub effective_damage: f32,
    pub cancelled: bool,
    pub reflect_to_attacker: f32,
}

/// Fold guest damage decisions in deterministic ascending mod load order.
pub fn fold_damage_decisions(
    base_damage: f32,
    decisions: impl IntoIterator<Item = DamageDecision>,
) -> FoldedDamageDecision {
    let mut effective = if base_damage.is_finite() {
        base_damage.max(0.0)
    } else {
        0.0
    };
    let mut cancelled = false;
    let mut total_reflect = 0.0f32;
    for raw in decisions {
        let d = raw.sanitized();
        if d.cancel {
            cancelled = true;
        }
        if !cancelled {
            effective = (effective * d.scale + d.flat_delta).max(0.0);
        }
        total_reflect = (total_reflect + d.reflect_to_attacker).clamp(0.0, MAX_DAMAGE_REFLECT);
    }
    if cancelled {
        effective = 0.0;
    }
    FoldedDamageDecision {
        effective_damage: effective,
        cancelled,
        reflect_to_attacker: total_reflect,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectileVisual {
    Form(u32),
    Asset(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectileSpec {
    pub visual: ProjectileVisual,
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub speed: f32,
    pub gravity_scale: f32,
    pub homing_target: Option<u32>,
    pub homing_turn_rate: f32,
    pub max_bounces: u8,
    pub damage: f32,
    pub shooter: Option<u32>,
    pub impact_radius: f32,
    pub impact_color: Rgba,
    pub lifetime_secs: f32,
}

// ---------------------------------------------------------------------------
// Validation Helpers
// ---------------------------------------------------------------------------

pub fn validate_rgba(c: Rgba, field: &str) -> Result<Rgba, String> {
    for (chan, val) in [("r", c.r), ("g", c.g), ("b", c.b), ("a", c.a)] {
        if !val.is_finite() || !(0.0..=1.0).contains(&val) {
            return Err(format!(
                "{field}.{chan} must be finite in [0.0, 1.0], got {val}"
            ));
        }
    }
    Ok(c)
}

fn validate_hud_coord(v: f32, field: &str) -> Result<f32, String> {
    validate_range(v, -0.5, 1.5, field)?;
    Ok(v)
}

fn validate_hud_size(v: f32, field: &str) -> Result<f32, String> {
    validate_positive_max(v, 2.0, field)?;
    Ok(v)
}

fn validate_hud_z(z: i32) -> Result<i32, String> {
    if !(MIN_HUD_Z_ORDER..=MAX_HUD_Z_ORDER).contains(&z) {
        return Err(format!(
            "z-order must be in [{MIN_HUD_Z_ORDER}, {MAX_HUD_Z_ORDER}], got {z}"
        ));
    }
    Ok(z)
}

fn validate_ttl(ttl: Option<f32>) -> Result<Option<f32>, String> {
    match ttl {
        None => Ok(None),
        Some(v) => {
            validate_positive_max(v, MAX_HUD_TTL_SECS, "ttl-secs")?;
            Ok(Some(v))
        }
    }
}

pub fn validate_hud_rect_spec(spec: &HudRectSpec) -> Result<HudRectSpec, String> {
    Ok(HudRectSpec {
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        w: validate_hud_size(spec.w, "w")?,
        h: validate_hud_size(spec.h, "h")?,
        fill: validate_rgba(spec.fill, "fill")?,
        border_width: {
            validate_range(spec.border_width, 0.0, MAX_HUD_BORDER_WIDTH, "border-width")?;
            spec.border_width
        },
        border_color: validate_rgba(spec.border_color, "border-color")?,
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_hud_bar_spec(spec: &HudBarSpec) -> Result<HudBarSpec, String> {
    validate_range(spec.value, 0.0, 1.0, "value")?;
    if let Some(ref label) = spec.label {
        if label.len() > MAX_HUD_TEXT_BYTES {
            return Err(format!(
                "label exceeds {MAX_HUD_TEXT_BYTES} bytes (got {})",
                label.len()
            ));
        }
    }
    Ok(HudBarSpec {
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        w: validate_hud_size(spec.w, "w")?,
        h: validate_hud_size(spec.h, "h")?,
        value: spec.value,
        fill: validate_rgba(spec.fill, "fill")?,
        bg: validate_rgba(spec.bg, "bg")?,
        border_color: validate_rgba(spec.border_color, "border-color")?,
        label: spec.label.clone(),
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_hud_text_spec(spec: &HudTextSpec) -> Result<HudTextSpec, String> {
    if spec.text.len() > MAX_HUD_TEXT_BYTES {
        return Err(format!(
            "text exceeds {MAX_HUD_TEXT_BYTES} bytes (got {})",
            spec.text.len()
        ));
    }
    validate_range(
        spec.font_size,
        MIN_HUD_FONT_SIZE,
        MAX_HUD_FONT_SIZE,
        "font-size",
    )?;
    Ok(HudTextSpec {
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        text: spec.text.clone(),
        font_size: spec.font_size,
        color: validate_rgba(spec.color, "color")?,
        align: spec.align,
        shadow: spec.shadow,
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_hud_icon_spec(spec: &HudIconSpec) -> Result<HudIconSpec, String> {
    validate_asset_path(&spec.asset, &[".png", ".dds"], false, "icon asset")?;
    Ok(HudIconSpec {
        asset: spec.asset.clone(),
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        w: validate_hud_size(spec.w, "w")?,
        h: validate_hud_size(spec.h, "h")?,
        tint: validate_rgba(spec.tint, "tint")?,
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_radial_menu_spec(spec: &RadialMenuSpec) -> Result<RadialMenuSpec, String> {
    validate_range(spec.center_x, 0.0, 1.0, "center-x")?;
    validate_range(spec.center_y, 0.0, 1.0, "center-y")?;
    validate_range(spec.inner_radius, 0.0, 0.45, "inner-radius")?;
    validate_range(spec.outer_radius, 0.02, 0.5, "outer-radius")?;
    if spec.inner_radius >= spec.outer_radius {
        return Err("inner-radius must be strictly less than outer-radius".into());
    }
    if !(MIN_RADIAL_ENTRIES..=MAX_RADIAL_ENTRIES).contains(&spec.entries.len()) {
        return Err(format!(
            "radial menu requires {MIN_RADIAL_ENTRIES}..={MAX_RADIAL_ENTRIES} entries (got {})",
            spec.entries.len()
        ));
    }
    let mut entries = Vec::with_capacity(spec.entries.len());
    for (idx, entry) in spec.entries.iter().enumerate() {
        if entry.id.is_empty() || entry.id.len() > MAX_RADIAL_ID_BYTES {
            return Err(format!(
                "entries[{idx}].id must be 1..={MAX_RADIAL_ID_BYTES} bytes"
            ));
        }
        if entry.label.is_empty() || entry.label.len() > MAX_RADIAL_LABEL_BYTES {
            return Err(format!(
                "entries[{idx}].label must be 1..={MAX_RADIAL_LABEL_BYTES} bytes"
            ));
        }
        if let Some(ref icon) = entry.icon {
            validate_asset_path(icon, &[".png", ".dds"], false, "radial entry icon")?;
        }
        entries.push(RadialEntry {
            id: entry.id.clone(),
            label: entry.label.clone(),
            icon: entry.icon.clone(),
            color: validate_rgba(entry.color, "entry.color")?,
        });
    }
    Ok(RadialMenuSpec {
        center_x: spec.center_x,
        center_y: spec.center_y,
        inner_radius: spec.inner_radius,
        outer_radius: spec.outer_radius,
        entries,
        z_order: validate_hud_z(spec.z_order)?,
    })
}

/// A `player-melee.strike` request: the player strikes once, with no weapon (#8651).
#[derive(Clone, Debug, PartialEq)]
pub struct MeleeStrikeSpec {
    pub damage: f32,
    /// None: the player's own melee reach.
    pub reach: Option<f32>,
    /// Seconds before the blow lands; None: at once.
    pub delay: Option<f32>,
}

/// Damage finite and in `0..=10000`; a reach, when given, finite and in `1..=1000`.
pub fn validate_melee_strike(spec: &MeleeStrikeSpec) -> Result<(), String> {
    if !spec.damage.is_finite() || !(0.0..=MAX_MELEE_STRIKE_DAMAGE).contains(&spec.damage) {
        return Err(format!("melee strike damage must be finite and in 0..={MAX_MELEE_STRIKE_DAMAGE}"));
    }
    if let Some(r) = spec.reach {
        if !r.is_finite() || !(1.0..=MAX_MELEE_STRIKE_REACH).contains(&r) {
            return Err(format!("melee strike reach must be finite and in 1..={MAX_MELEE_STRIKE_REACH}"));
        }
    }
    if let Some(d) = spec.delay {
        if !d.is_finite() || !(0.0..=MAX_MELEE_STRIKE_DELAY).contains(&d) {
            return Err(format!("melee strike delay must be finite and in 0..={MAX_MELEE_STRIKE_DELAY}"));
        }
    }
    Ok(())
}

/// One pose of a `viewmodel.play-motion` motion (#8654).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewMotionKey {
    /// Seconds from the motion's start.
    pub time: f32,
    /// Game units in the view's frame: x right, y ahead, z up.
    pub offset: [f32; 3],
    /// Degrees about the eye: x pitch (up), y roll, z yaw (to the left).
    pub turn: [f32; 3],
}

/// A `viewmodel.play-motion` motion: from rest through the keys, then `settle` seconds
/// back to rest (#8654).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewMotionSpec {
    pub keys: Vec<ViewMotionKey>,
    pub settle: f32,
}

impl ViewMotionSpec {
    /// The motion's whole length, seconds: the last key's time plus the settle.
    pub fn length(&self) -> f32 {
        self.keys.last().map_or(0.0, |k| k.time) + self.settle
    }

    /// The pose at `t` seconds in: (offset, turn in degrees), eased (smoothstep) between
    /// rest at 0, each key, and rest again `settle` after the last key.
    pub fn pose_at(&self, t: f32) -> ([f32; 3], [f32; 3]) {
        let rest = ViewMotionKey { time: 0.0, offset: [0.0; 3], turn: [0.0; 3] };
        let end = ViewMotionKey { time: self.length(), ..rest };
        let mut prev = rest;
        for next in self.keys.iter().copied().chain(std::iter::once(end)) {
            if t <= next.time {
                let span = next.time - prev.time;
                let u = if span > 0.0 { ((t - prev.time) / span).clamp(0.0, 1.0) } else { 1.0 };
                let e = u * u * (3.0 - 2.0 * u);
                let mix = |a: [f32; 3], b: [f32; 3]| [a[0] + (b[0] - a[0]) * e, a[1] + (b[1] - a[1]) * e, a[2] + (b[2] - a[2]) * e];
                return (mix(prev.offset, next.offset), mix(prev.turn, next.turn));
            }
            prev = next;
        }
        ([0.0; 3], [0.0; 3])
    }
}

/// An approach ring: 0 (clears) up to [`MAX_APPROACH_RING`], finite (#8668).
pub fn validate_approach_ring(ring: f32) -> Result<(), String> {
    if !ring.is_finite() || !(0.0..=MAX_APPROACH_RING).contains(&ring) {
        return Err(format!("ring must be 0..={MAX_APPROACH_RING}"));
    }
    Ok(())
}

/// A wall only the player is stopped by (`player-barrier.set-wall`, #8670): its ends'
/// x and y, its bottom and top heights. Game units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerWallSpec {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub bottom: f32,
    pub top: f32,
}

/// A wall key of 1..=[`MAX_PLAYER_WALL_KEY`] characters.
pub fn validate_player_wall_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.chars().count() > MAX_PLAYER_WALL_KEY {
        return Err(format!("wall key must be 1..={MAX_PLAYER_WALL_KEY} characters"));
    }
    Ok(())
}

/// Finite; at most [`MAX_PLAYER_WALL_LENGTH`] long; top above bottom.
pub fn validate_player_wall(key: &str, wall: &PlayerWallSpec) -> Result<(), String> {
    validate_player_wall_key(key)?;
    let all = [wall.a[0], wall.a[1], wall.b[0], wall.b[1], wall.bottom, wall.top];
    if all.iter().any(|v| !v.is_finite()) {
        return Err("wall values must be finite".into());
    }
    if (wall.b[0] - wall.a[0]).hypot(wall.b[1] - wall.a[1]) > MAX_PLAYER_WALL_LENGTH {
        return Err(format!("a wall is at most {MAX_PLAYER_WALL_LENGTH} units long"));
    }
    if wall.top <= wall.bottom {
        return Err("a wall's top must be above its bottom".into());
    }
    Ok(())
}

/// 1..=16 keys at increasing times above 0 and at most 5 s; each offset at most 64
/// units long, each turn within ±90°; settle 0..=2 s; everything finite.
pub fn validate_view_motion(spec: &ViewMotionSpec) -> Result<(), String> {
    if spec.keys.is_empty() || spec.keys.len() > MAX_VIEW_MOTION_KEYS {
        return Err(format!("a motion needs 1..={MAX_VIEW_MOTION_KEYS} keys"));
    }
    if !spec.settle.is_finite() || !(0.0..=MAX_VIEW_MOTION_SETTLE).contains(&spec.settle) {
        return Err(format!("settle must be finite and in 0..={MAX_VIEW_MOTION_SETTLE}"));
    }
    let mut last = 0.0;
    for (i, k) in spec.keys.iter().enumerate() {
        if !k.time.is_finite() || k.time <= last || k.time > MAX_VIEW_MOTION_SECONDS {
            return Err(format!("key {i}: time must be above the previous key's (or 0) and at most {MAX_VIEW_MOTION_SECONDS}"));
        }
        last = k.time;
        if !k.offset.iter().chain(&k.turn).all(|v| v.is_finite()) {
            return Err(format!("key {i}: offset and turn must be finite"));
        }
        if k.offset.iter().map(|v| v * v).sum::<f32>().sqrt() > MAX_VIEW_MOTION_OFFSET {
            return Err(format!("key {i}: offset must be at most {MAX_VIEW_MOTION_OFFSET} units long"));
        }
        if k.turn.iter().any(|v| v.abs() > MAX_VIEW_MOTION_TURN_DEG) {
            return Err(format!("key {i}: each turn must be within ±{MAX_VIEW_MOTION_TURN_DEG}°"));
        }
    }
    Ok(())
}

pub fn validate_projectile_spec(spec: &ProjectileSpec) -> Result<ProjectileSpec, String> {
    match &spec.visual {
        ProjectileVisual::Form(id) => {
            if *id == 0 {
                return Err("projectile visual form-id must be non-zero".into());
            }
        }
        ProjectileVisual::Asset(path) => {
            validate_asset_path(path, &[".glb", ".gltf", ".nif"], true, "projectile asset")?;
        }
    }
    validate_vec3(spec.origin, "origin")?;
    validate_nonzero_vec3(spec.direction, "direction")?;
    let len = (spec.direction[0] * spec.direction[0]
        + spec.direction[1] * spec.direction[1]
        + spec.direction[2] * spec.direction[2])
        .sqrt();
    let direction = [
        spec.direction[0] / len,
        spec.direction[1] / len,
        spec.direction[2] / len,
    ];
    validate_range(
        spec.speed,
        MIN_PROJECTILE_SPEED,
        MAX_PROJECTILE_SPEED,
        "speed",
    )?;
    validate_range(
        spec.gravity_scale,
        MIN_PROJECTILE_GRAVITY,
        MAX_PROJECTILE_GRAVITY,
        "gravity-scale",
    )?;
    validate_range(
        spec.homing_turn_rate,
        0.0,
        MAX_HOMING_TURN_RATE,
        "homing-turn-rate",
    )?;
    if spec.max_bounces > MAX_PROJECTILE_BOUNCES {
        return Err(format!(
            "max-bounces must be <= {MAX_PROJECTILE_BOUNCES}, got {}",
            spec.max_bounces
        ));
    }
    validate_range(spec.damage, 0.0, MAX_PROJECTILE_DAMAGE, "damage")?;
    validate_range(
        spec.impact_radius,
        0.0,
        MAX_PROJECTILE_IMPACT_RADIUS,
        "impact-radius",
    )?;
    let impact_color = validate_rgba(spec.impact_color, "impact-color")?;
    validate_range(
        spec.lifetime_secs,
        MIN_PROJECTILE_LIFETIME_SECS,
        MAX_PROJECTILE_LIFETIME_SECS,
        "lifetime-secs",
    )?;
    Ok(ProjectileSpec {
        visual: spec.visual.clone(),
        origin: spec.origin,
        direction,
        speed: spec.speed,
        gravity_scale: spec.gravity_scale,
        homing_target: spec.homing_target,
        homing_turn_rate: spec.homing_turn_rate,
        max_bounces: spec.max_bounces,
        damage: spec.damage,
        shooter: spec.shooter,
        impact_radius: spec.impact_radius,
        impact_color,
        lifetime_secs: spec.lifetime_secs,
    })
}

// ---------------------------------------------------------------------------
// Host Commands & Bridge Trait
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2b1Command {
    DrawStroke {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudRectSpec,
        radius: Option<f32>,
    },
    DrawRect {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudRectSpec,
    },
    UpdateRect {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudRectSpec,
    },
    DrawBar {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudBarSpec,
    },
    UpdateBar {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudBarSpec,
    },
    DrawText {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudTextSpec,
    },
    UpdateText {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudTextSpec,
    },
    DrawIcon {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudIconSpec,
    },
    DrawRadialMenu {
        owner: OwnerScope,
        token: HandleToken,
        spec: RadialMenuSpec,
    },
    SpawnProjectile {
        owner: OwnerScope,
        token: HandleToken,
        spec: ProjectileSpec,
    },
    /// `player-melee.strike` (#8651): no handle; the blow is resolved at the next combat step.
    MeleeStrike {
        owner: OwnerScope,
        spec: MeleeStrikeSpec,
    },
    /// `viewmodel.play-motion` (#8654).
    PlayViewMotion {
        owner: OwnerScope,
        spec: ViewMotionSpec,
    },
    /// `viewmodel.stop-motions` (#8654).
    StopViewMotions {
        owner: OwnerScope,
    },
    /// `ai-pursuit.set-approach` (#8668): `actor` as the mod names it.
    SetAiApproach {
        owner: OwnerScope,
        actor: u32,
        ring: f32,
    },
    /// `game-controls.set-blocked` (#8669): `name` is a game control's INI name.
    SetControlBlocked {
        owner: OwnerScope,
        name: String,
        blocked: bool,
    },
    /// `player-barrier.set-wall` (#8670).
    SetPlayerWall {
        owner: OwnerScope,
        key: String,
        wall: PlayerWallSpec,
    },
    /// `player-barrier.remove-wall` (#8670).
    RemovePlayerWall {
        owner: OwnerScope,
        key: String,
    },
    /// `player-weapons.swap-to` (#8671).
    SwapWeapon {
        owner: OwnerScope,
        item: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2b1Action {
    Command(Phase2b1Command),
    Scope(ScopeEvent),
}

/// Engine-supplied adapter for Phase 2B.1 (`hud-overlay` & `combat-pipeline`).
pub trait Phase2b1Host: Send + Sync {
    /// Project a game world position (Z-up) into normalized `0.0..=1.0` screen space.
    fn world_to_screen(&self, pos: [f32; 3]) -> Option<ScreenPoint>;

    /// The colour the player has the HUD in now, 0 to 1 a channel.
    fn hud_color(&self) -> [f32; 3] {
        [1.0; 3]
    }

    /// The screen's size in logical pixels (`screen-v04.size`), once there is a window.
    fn screen_size(&self) -> Option<[f32; 2]> {
        None
    }

    /// Apply a committed Phase 2B.1 command or scope teardown event.
    fn apply_action(&self, action: Phase2b1Action);

    /// Drain handles whose lifetime expired or whose async load failed in the engine
    /// so [`OwnedHandleRegistry`] reclaims them.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }

    /// Drain radial menu selections as `(owner_mod_id, handle_token, entry_id)`.
    fn drain_radial_events(&self) -> Vec<(String, u64, String)> {
        Vec::new()
    }
}

/// Recording test host for Phase 2B.1 unit and 2-way (Rust == Luau) parity tests.
#[derive(Clone, Default)]
pub struct RecordingPhase2b1Host {
    inner: Arc<Mutex<RecordingInner>>,
}

#[derive(Default)]
struct RecordingInner {
    actions: Vec<Phase2b1Action>,
    screen_point: Option<ScreenPoint>,
    screen_size: Option<[f32; 2]>,
    hud_color: [f32; 3],
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    radial_events: Vec<(String, u64, String)>,
}

impl RecordingPhase2b1Host {
    pub fn set_screen_point(&self, point: Option<ScreenPoint>) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .screen_point = point;
    }

    pub fn set_hud_color(&self, color: [f32; 3]) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hud_color = color;
    }

    pub fn push_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    pub fn push_radial_event(&self, owner_mod_id: String, handle: u64, entry_id: String) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .radial_events
            .push((owner_mod_id, handle, entry_id));
    }

    pub fn actions(&self) -> Vec<Phase2b1Action> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
    }

    pub fn commands(&self) -> Vec<Phase2b1Command> {
        self.actions()
            .into_iter()
            .filter_map(|a| match a {
                Phase2b1Action::Command(c) => Some(c),
                Phase2b1Action::Scope(_) => None,
            })
            .collect()
    }

    pub fn take_actions(&self) -> Vec<Phase2b1Action> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .actions,
        )
    }
}

impl RecordingPhase2b1Host {
    /// What `screen_size` answers.
    pub fn set_screen_size(&self, size: Option<[f32; 2]>) {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).screen_size = size;
    }
}

impl Phase2b1Host for RecordingPhase2b1Host {
    fn screen_size(&self) -> Option<[f32; 2]> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).screen_size
    }

    fn world_to_screen(&self, pos: [f32; 3]) -> Option<ScreenPoint> {
        if !pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.screen_point.or(Some(ScreenPoint {
            x: 0.5,
            y: 0.5,
            depth: 100.0,
            on_screen: true,
        }))
    }

    fn hud_color(&self) -> [f32; 3] {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hud_color
    }

    fn apply_action(&self, action: Phase2b1Action) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .push(action);
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }

    fn drain_radial_events(&self) -> Vec<(String, u64, String)> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .radial_events,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_dot_asset_extensions() {
        let bad_icon = HudIconSpec {
            asset: "assets/icons/notpng".into(),
            x: 0.1,
            y: 0.1,
            w: 0.1,
            h: 0.1,
            tint: Rgba::WHITE,
            z_order: 0,
            ttl_secs: None,
        };
        assert!(validate_hud_icon_spec(&bad_icon).is_err());

        let good_icon = HudIconSpec {
            asset: "assets/icons/ok.png".into(),
            ..bad_icon
        };
        assert!(validate_hud_icon_spec(&good_icon).is_ok());

        let bad_radial = RadialMenuSpec {
            center_x: 0.5,
            center_y: 0.5,
            inner_radius: 0.05,
            outer_radius: 0.2,
            entries: vec![
                RadialEntry {
                    id: "a".into(),
                    label: "A".into(),
                    icon: Some("assets/icons/notdds".into()),
                    color: Rgba::WHITE,
                },
                RadialEntry {
                    id: "b".into(),
                    label: "B".into(),
                    icon: None,
                    color: Rgba::WHITE,
                },
            ],
            z_order: 0,
        };
        assert!(validate_radial_menu_spec(&bad_radial).is_err());

        let bad_proj = ProjectileSpec {
            visual: ProjectileVisual::Asset("assets/meshes/notglb".into()),
            origin: [0.0, 0.0, 0.0],
            direction: [0.0, 1.0, 0.0],
            speed: 100.0,
            gravity_scale: 0.0,
            homing_target: None,
            homing_turn_rate: 0.0,
            max_bounces: 0,
            damage: 10.0,
            shooter: None,
            impact_radius: 0.0,
            impact_color: Rgba::WHITE,
            lifetime_secs: 1.0,
        };
        assert!(validate_projectile_spec(&bad_proj).is_err());

        let good_proj = ProjectileSpec {
            visual: ProjectileVisual::Asset("assets/meshes/ok.glb".into()),
            ..bad_proj
        };
        assert!(validate_projectile_spec(&good_proj).is_ok());
    }
}

#[cfg(test)]
mod view_motion_tests {
    use super::*;

    fn key(time: f32, y: f32, pitch: f32) -> ViewMotionKey {
        ViewMotionKey { time, offset: [0.0, y, 0.0], turn: [pitch, 0.0, 0.0] }
    }

    /// A motion starts at rest, passes through each key, eases between them, and is back
    /// at rest `settle` after the last key (#8654).
    #[test]
    fn view_motions_ease_from_rest_through_their_keys_back_to_rest() {
        let m = ViewMotionSpec { keys: vec![key(0.1, 10.0, 20.0), key(0.3, 4.0, 0.0)], settle: 0.2 };
        assert_eq!(m.length(), 0.5);
        assert_eq!(m.pose_at(0.0), ([0.0; 3], [0.0; 3]));
        assert_eq!(m.pose_at(0.1), ([0.0, 10.0, 0.0], [20.0, 0.0, 0.0]));
        // Halfway between rest and the first key: smoothstep(0.5) = 0.5.
        assert_eq!(m.pose_at(0.05), ([0.0, 5.0, 0.0], [10.0, 0.0, 0.0]));
        // A quarter of the way: smoothstep(0.25) = 0.15625, eased in.
        let (o, _) = m.pose_at(0.025);
        assert!((o[1] - 1.5625).abs() < 1e-4, "{o:?}");
        assert_eq!(m.pose_at(0.3), ([0.0, 4.0, 0.0], [0.0; 3]));
        assert_eq!(m.pose_at(0.5), ([0.0; 3], [0.0; 3]));
        assert_eq!(m.pose_at(9.0), ([0.0; 3], [0.0; 3]));
    }

    #[test]
    fn view_motions_are_checked() {
        let ok = ViewMotionSpec { keys: vec![key(0.1, 10.0, 20.0)], settle: 0.2 };
        assert!(validate_view_motion(&ok).is_ok());
        let bad = |m: ViewMotionSpec| validate_view_motion(&m).is_err();
        assert!(bad(ViewMotionSpec { keys: vec![], settle: 0.1 }));
        assert!(bad(ViewMotionSpec { keys: vec![key(0.0, 1.0, 0.0)], settle: 0.1 }), "a key at 0 is rest");
        assert!(bad(ViewMotionSpec { keys: vec![key(0.2, 1.0, 0.0), key(0.1, 1.0, 0.0)], settle: 0.1 }));
        assert!(bad(ViewMotionSpec { keys: vec![key(6.0, 1.0, 0.0)], settle: 0.1 }));
        assert!(bad(ViewMotionSpec { keys: vec![key(0.1, 65.0, 0.0)], settle: 0.1 }));
        assert!(bad(ViewMotionSpec { keys: vec![key(0.1, 1.0, 91.0)], settle: 0.1 }));
        assert!(bad(ViewMotionSpec { keys: vec![key(0.1, f32::NAN, 0.0)], settle: 0.1 }));
        assert!(bad(ViewMotionSpec { keys: vec![key(0.1, 1.0, 0.0)], settle: 3.0 }));
        assert!(bad(ViewMotionSpec { keys: (1..=17).map(|i| key(i as f32 * 0.1, 0.0, 0.0)).collect(), settle: 0.0 }));
        assert!(validate_melee_strike(&MeleeStrikeSpec { damage: 1.0, reach: None, delay: Some(2.5) }).is_err());
        assert!(validate_melee_strike(&MeleeStrikeSpec { damage: 1.0, reach: None, delay: Some(0.15) }).is_ok());
    }
}
