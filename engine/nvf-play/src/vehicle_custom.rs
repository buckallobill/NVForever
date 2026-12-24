//! General vehicle ownership, engine upgrades, and dashboard bobblehead spring physics.
//!
//! Keeps vehicle customization rules data-driven and mod-agnostic:
//! - [`VehicleOwner`] + [`decide_vehicle_entry`] govern whether entering a vehicle is free
//!   (unowned, owned by the player, or owned by a co-op party member) or stealing (owned by
//!   an NPC or faction).
//! - [`engine_upgrade_multipliers`], [`apply_engine_upgrade_tuning`], and
//!   [`apply_bike_engine_upgrade`] compute stage-based top-speed and torque scaling.
//! - [`BobbleSpring`] simulates a damped harmonic oscillator (~2.5 Hz, zeta = 0.12, ±25° clamp)
//!   on a bobblehead neck pivot driven by chassis acceleration (lateral, longitudinal, vertical).
//! - [`VehicleCustomState`] drains queued `fnv_game::game::VehicleCustomCmd` commands from code
//!   mods and mirrors them to [`crate::codemod_p2d::Phase2dBridge`] and [`crate::codemod_ride`].

use bevy::prelude::*;
use fnv_codemod::owned_handles::HandleToken;
use fnv_phys::VehicleTuning as PhysVehicleTuning;
use std::collections::BTreeMap;
use std::f32::consts::PI;

/// Maximum supported engine upgrade stage.
pub const ENGINE_STAGE_MAX: u8 = 2;

/// Maximum supported armor upgrade tier (`1` Light, `2` Medium, `3` Heavy).
pub const ARMOR_TIER_MAX: u8 = 3;

/// Maximum supported storage upgrade tier (`1` Small, `2` Medium, `3` Large).
pub const STORAGE_TIER_MAX: u8 = 3;

/// Valid vehicle paint wear stages (`1..=4`).
pub const PAINT_STAGE_MIN: u8 = 1;
pub const PAINT_STAGE_MAX: u8 = 4;

/// Baked texture prefixes per wear stage (`1..=4`), matching `bake.py` / `recolor.py`.
pub const PAINT_STAGE_NAMES: [&str; 4] = ["01_light", "02_used", "03_weathered", "04_heavy"];

/// Default material name & asset directory for bike paint sets.
pub const DEFAULT_PAINT_MATERIAL: &str = "Material.008";
pub const DEFAULT_PAINT_DIR: &str = "assets/textures-paint";

/// Named color palette copied from `bike-textures/recolor-kit/recolor.py`.
pub const PAINT_PALETTE: &[(&str, [u8; 3])] = &[
    ("white", [213, 211, 202]),
    ("orange", [195, 104, 37]),
    ("magenta", [156, 71, 135]),
    ("light_blue", [104, 160, 188]),
    ("yellow", [186, 152, 49]),
    ("lime", [118, 163, 51]),
    ("pink", [194, 128, 150]),
    ("gray", [76, 79, 82]),
    ("light_gray", [153, 155, 150]),
    ("cyan", [69, 113, 119]),
    ("teal", [69, 113, 119]),
    ("purple", [104, 71, 145]),
    ("blue", [57, 83, 151]),
    ("brown", [116, 78, 51]),
    ("green", [74, 105, 59]),
    ("red", [164, 53, 47]),
    ("black", [33, 35, 37]),
];

/// Parse a paint color string accepting `#RRGGBB`, `RRGGBB`, `"R,G,B"`, or a named
/// color from [`PAINT_PALETTE`] (case-insensitive, spaces/hyphens normalized to `_`).
pub fn parse_paint_color(input: &str) -> Result<[u8; 3], String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("empty paint color".into());
    }
    let key = trimmed
        .to_ascii_lowercase()
        .replace([' ', '-'], "_");
    if let Some(&(_, rgb)) = PAINT_PALETTE.iter().find(|&&(name, _)| name == key) {
        return Ok(rgb);
    }
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex[0..2], 16).map_err(|e| e.to_string())?;
        let g = u8::from_str_radix(&hex[2..4], 16).map_err(|e| e.to_string())?;
        let b = u8::from_str_radix(&hex[4..6], 16).map_err(|e| e.to_string())?;
        return Ok([r, g, b]);
    }
    let parts: Vec<&str> = trimmed.split(',').collect();
    if parts.len() == 3 {
        let mut rgb = [0u8; 3];
        for (dst, raw) in rgb.iter_mut().zip(parts.iter()) {
            let val: u16 = raw
                .trim()
                .parse()
                .map_err(|_| format!("invalid RGB channel {:?}", raw.trim()))?;
            if val > 255 {
                return Err(format!("RGB channel {val} out of 0..=255 range"));
            }
            *dst = val as u8;
        }
        return Ok(rgb);
    }
    Err(format!(
        "invalid paint color {input:?} (use #RRGGBB, R,G,B, or a palette name such as teal)"
    ))
}

/// Parse a wear stage (`1`..=`4` or `"light"`, `"used"`, `"weathered"`, `"heavy"`).
pub fn parse_paint_stage(input: &str) -> Result<u8, String> {
    match input.trim().to_ascii_lowercase().as_str() {
        "1" | "light" | "01_light" => Ok(1),
        "2" | "used" | "02_used" => Ok(2),
        "3" | "weathered" | "03_weathered" => Ok(3),
        "4" | "heavy" | "04_heavy" => Ok(4),
        other => Err(format!(
            "invalid wear stage {other:?} (use 1-4 or light/used/weathered/heavy)"
        )),
    }
}

/// Map a 1-based wear stage (`1..=4`) to its baked texture filename prefix.
pub fn paint_stage_name(stage: u8) -> Option<&'static str> {
    if (PAINT_STAGE_MIN..=PAINT_STAGE_MAX).contains(&stage) {
        Some(PAINT_STAGE_NAMES[(stage - 1) as usize])
    } else {
        None
    }
}

/// Normalize a mod-relative paint texture directory (e.g. `"textures-paint"` -> `"assets/textures-paint"`).
pub fn normalize_paint_dir(dir: &str) -> String {
    let clean = dir.trim().replace('\\', "/");
    let clean = clean.trim_matches('/');
    if clean.is_empty() {
        DEFAULT_PAINT_DIR.to_owned()
    } else if clean.starts_with("assets/") || clean == "assets" {
        clean.to_owned()
    } else {
        format!("assets/{clean}")
    }
}

/// Per-vehicle paint configuration (independent RGB + wear stage `1..=4`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VehiclePaintSpec {
    pub rgb: [u8; 3],
    pub stage: u8,
    pub material: String,
    pub dir: String,
}

impl VehiclePaintSpec {
    pub fn new(rgb: [u8; 3], stage: u8, material: Option<&str>, dir: Option<&str>) -> Self {
        let mat = material
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_PAINT_MATERIAL)
            .to_owned();
        let norm_dir = dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_paint_dir)
            .unwrap_or_else(|| DEFAULT_PAINT_DIR.to_owned());
        Self {
            rgb,
            stage: stage.clamp(PAINT_STAGE_MIN, PAINT_STAGE_MAX),
            material: mat,
            dir: norm_dir,
        }
    }
}

/// Stage 1 engine upgrade multipliers (+12% top speed, +10% torque).
pub const ENGINE_STAGE_1_SPEED_MULT: f32 = 1.12;
pub const ENGINE_STAGE_1_TORQUE_MULT: f32 = 1.10;

/// Stage 2 engine upgrade multipliers (+25% top speed, +20% torque).
pub const ENGINE_STAGE_2_SPEED_MULT: f32 = 1.25;
pub const ENGINE_STAGE_2_TORQUE_MULT: f32 = 1.20;

/// Bobblehead spring natural frequency in Hz (~2.5 Hz).
pub const BOBBLE_FREQ_HZ: f32 = 2.5;
/// Bobblehead spring damping ratio (light damping, zeta = 0.12).
pub const BOBBLE_ZETA: f32 = 0.12;
/// Maximum angular deflection of the bobblehead on its neck pivot (degrees).
pub const BOBBLE_MAX_ANGLE_DEG: f32 = 25.0;
/// Maximum angular deflection in radians.
pub const BOBBLE_MAX_ANGLE_RAD: f32 = BOBBLE_MAX_ANGLE_DEG * PI / 180.0;
/// Maximum vertical bounce displacement in metres on bumps.
pub const BOBBLE_MAX_BOUNCE_M: f32 = 0.010;

/// Default vehicle shop price table in caps (single source of truth matching the mod table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleShopPrices {
    pub bike: u32,
    pub truck: u32,
    pub highwayman: u32,
    pub engine_stage_1: u32,
    pub engine_stage_2: u32,
    pub bobblehead: u32,
    pub armor_light: u32,
    pub armor_medium: u32,
    pub armor_heavy: u32,
    pub storage_small: u32,
    pub storage_medium: u32,
    pub storage_large: u32,
    pub paint_change: u32,
}

pub const DEFAULT_SHOP_PRICES: VehicleShopPrices = VehicleShopPrices {
    bike: 1500,
    truck: 3500,
    highwayman: 5000,
    engine_stage_1: 750,
    engine_stage_2: 1500,
    bobblehead: 250,
    armor_light: 600,
    armor_medium: 1200,
    armor_heavy: 2200,
    storage_small: 400,
    storage_medium: 900,
    storage_large: 1600,
    paint_change: 200,
};

impl VehicleShopPrices {
    /// Price in caps for a vehicle kind (`"bike"`, `"truck"`, `"highwayman"`).
    pub fn vehicle_price(&self, kind: &str) -> Option<u32> {
        match kind.to_ascii_lowercase().as_str() {
            "bike" | "moto" | "motorcycle" => Some(self.bike),
            "truck" | "corvega_pickup" => Some(self.truck),
            "highwayman" => Some(self.highwayman),
            _ => None,
        }
    }

    /// Price in caps for the next engine upgrade stage (`1` or `2`).
    pub fn engine_stage_price(&self, target_stage: u8) -> Option<u32> {
        match target_stage {
            1 => Some(self.engine_stage_1),
            2 => Some(self.engine_stage_2),
            _ => None,
        }
    }

    /// Price in caps for an armor tier (`1` Light, `2` Medium, `3` Heavy).
    pub fn armor_tier_price(&self, target_tier: u8) -> Option<u32> {
        match target_tier {
            1 => Some(self.armor_light),
            2 => Some(self.armor_medium),
            3 => Some(self.armor_heavy),
            _ => None,
        }
    }

    /// Price in caps for a storage tier (`1` Small, `2` Medium, `3` Large).
    pub fn storage_tier_price(&self, target_tier: u8) -> Option<u32> {
        match target_tier {
            1 => Some(self.storage_small),
            2 => Some(self.storage_medium),
            3 => Some(self.storage_large),
            _ => None,
        }
    }
}

/// Tag attached to mesh-instance ride entities (`RideMesh`) so engine systems can match
/// them directly to their code-mod handle token (`mod_scope.token(handle)`).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VehicleHandleToken(pub u64);

/// Who owns a vehicle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VehicleOwner {
    /// Unowned / free for anyone to drive.
    #[default]
    None,
    /// Owned by the local player (free for the player and their co-op party).
    Player,
    /// Owned by a specific co-op player peer ID (free for that player and their co-op party).
    CoopPlayer(u8),
    /// Owned by an NPC (base or reference FormID); entering counts as stealing.
    Npc(u32),
    /// Owned by a faction (FormID); entering counts as stealing unless player is a member.
    Faction(u32),
}

impl VehicleOwner {
    pub fn parse(kind: &str, id: u32) -> Self {
        match kind.to_ascii_lowercase().as_str() {
            "player" => Self::Player,
            "peer" | "coop" | "coop_player" => Self::CoopPlayer((id & 0xFF) as u8),
            "npc" if id != 0 => Self::Npc(id),
            "faction" if id != 0 => Self::Faction(id),
            _ => Self::None,
        }
    }

    pub fn as_parts(self) -> (&'static str, u32) {
        match self {
            Self::None => ("none", 0),
            Self::Player => ("player", 0),
            Self::CoopPlayer(peer) => ("coop", u32::from(peer)),
            Self::Npc(id) => ("npc", id),
            Self::Faction(id) => ("faction", id),
        }
    }

    pub fn is_player_owned(self) -> bool {
        matches!(self, Self::Player | Self::CoopPlayer(_))
    }
}

/// Outcome of deciding whether entering a vehicle is free or stealing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StealDecision {
    Free,
    Steal { victim: u32 },
}

/// Decide whether entering a vehicle owned by `owner` is free or triggers stealing.
///
/// - `VehicleOwner::None`: free for everyone.
/// - `VehicleOwner::Player`: free for the player and their co-op party.
/// - `VehicleOwner::CoopPlayer(owner_peer)`: free for that peer and anyone in the co-op party.
/// - `VehicleOwner::Npc(id)` / `VehicleOwner::Faction(id)`: stealing against `id`.
pub fn decide_vehicle_entry(
    owner: VehicleOwner,
    entering_peer: Option<u8>,
    in_coop_party: bool,
) -> StealDecision {
    match owner {
        VehicleOwner::None | VehicleOwner::Player => StealDecision::Free,
        VehicleOwner::CoopPlayer(owner_peer) => {
            if in_coop_party || entering_peer == Some(owner_peer) {
                StealDecision::Free
            } else {
                StealDecision::Steal {
                    victim: u32::from(owner_peer),
                }
            }
        }
        VehicleOwner::Npc(id) | VehicleOwner::Faction(id) => {
            if id == 0 {
                StealDecision::Free
            } else {
                StealDecision::Steal { victim: id }
            }
        }
    }
}

/// Return `(top_speed_multiplier, torque_multiplier)` for `stage` (`0`, `1`, or `2`).
pub fn engine_upgrade_multipliers(stage: u8) -> (f32, f32) {
    match stage {
        0 => (1.0, 1.0),
        1 => (ENGINE_STAGE_1_SPEED_MULT, ENGINE_STAGE_1_TORQUE_MULT),
        _ => (ENGINE_STAGE_2_SPEED_MULT, ENGINE_STAGE_2_TORQUE_MULT),
    }
}

/// Apply engine upgrade `stage` to a Phase 2D vehicle's physics tuning.
pub fn apply_engine_upgrade_tuning(mut base: PhysVehicleTuning, stage: u8) -> PhysVehicleTuning {
    let (speed_mult, torque_mult) = engine_upgrade_multipliers(stage);
    base.max_speed_units *= speed_mult;
    base.engine_force *= torque_mult;
    base
}

/// Apply engine upgrade `stage` to a kinematic motorcycle's `(max_speed, accel)`.
pub fn apply_bike_engine_upgrade(base_speed: f32, base_accel: f32, stage: u8) -> (f32, f32) {
    let (speed_mult, torque_mult) = engine_upgrade_multipliers(stage);
    (base_speed * speed_mult, base_accel * torque_mult)
}

/// Armor upgrade physical & survivability stats per tier (`0` Stock, `1` Light, `2` Medium, `3` Heavy).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmorTierStats {
    pub health_mult: f32,
    pub damage_resist: f32,
    pub accel_mult: f32,
    pub mass_mult: f32,
}

/// Return health multiplier, damage resistance fraction, acceleration multiplier (heavier armor
/// accelerates slightly slower), and mass multiplier for armor `tier` (`0..=3`).
pub fn armor_tier_stats(tier: u8) -> ArmorTierStats {
    match tier {
        0 => ArmorTierStats {
            health_mult: 1.00,
            damage_resist: 0.00,
            accel_mult: 1.00,
            mass_mult: 1.00,
        },
        1 => ArmorTierStats {
            health_mult: 1.25,
            damage_resist: 0.15,
            accel_mult: 0.96,
            mass_mult: 1.08,
        },
        2 => ArmorTierStats {
            health_mult: 1.55,
            damage_resist: 0.30,
            accel_mult: 0.91,
            mass_mult: 1.18,
        },
        _ => ArmorTierStats {
            health_mult: 2.00,
            damage_resist: 0.45,
            accel_mult: 0.85,
            mass_mult: 1.30,
        },
    }
}

/// Compute effective incoming damage after applying armor tier damage resistance.
pub fn apply_armor_damage_reduction(raw_damage: f32, armor_tier: u8) -> f32 {
    if !raw_damage.is_finite() || raw_damage <= 0.0 {
        return 0.0;
    }
    let stats = armor_tier_stats(armor_tier);
    (raw_damage * (1.0 - stats.damage_resist)).max(0.0)
}

/// Apply both engine stage and armor tier to a Phase 2D vehicle's physics tuning.
pub fn apply_vehicle_upgrade_tuning(
    base: PhysVehicleTuning,
    engine_stage: u8,
    armor_tier: u8,
) -> PhysVehicleTuning {
    let mut upgraded = apply_engine_upgrade_tuning(base, engine_stage);
    let armor = armor_tier_stats(armor_tier);
    upgraded.engine_force *= armor.accel_mult;
    upgraded
}

/// Apply both engine stage and armor tier to a motorcycle's `(max_speed, accel)`.
pub fn apply_bike_upgrades(
    base_speed: f32,
    base_accel: f32,
    engine_stage: u8,
    armor_tier: u8,
) -> (f32, f32) {
    let (spd, acc) = apply_bike_engine_upgrade(base_speed, base_accel, engine_stage);
    let armor = armor_tier_stats(armor_tier);
    (spd, acc * armor.accel_mult)
}

/// Bonus trunk weight capacity (lbs) granted by storage upgrade `tier` (`0..=3`).
pub fn storage_tier_bonus_capacity(tier: u8) -> f32 {
    match tier {
        0 => 0.0,
        1 => 100.0,
        2 => 250.0,
        _ => 450.0,
    }
}

/// Effective vehicle trunk capacity given base capacity and storage tier (`0..=3`).
pub fn effective_trunk_capacity(base_capacity: f32, storage_tier: u8) -> f32 {
    (base_capacity.max(0.0)) + storage_tier_bonus_capacity(storage_tier)
}

/// Purchase availability for a tiered upgrade row in the mechanic UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TierPurchaseState {
    Owned,
    Available { price: u32 },
    Unaffordable { price: u32 },
    Invalid,
}

/// Evaluate tier ownership and caps affordability for an upgrade tier (`target_tier >= 1`).
pub fn evaluate_tier_purchase(
    current_tier: u8,
    target_tier: u8,
    price: Option<u32>,
    player_caps: u32,
) -> TierPurchaseState {
    let Some(cost) = price else {
        return TierPurchaseState::Invalid;
    };
    if target_tier == 0 {
        return TierPurchaseState::Invalid;
    }
    if current_tier >= target_tier {
        return TierPurchaseState::Owned;
    }
    if player_caps >= cost {
        TierPurchaseState::Available { price: cost }
    } else {
        TierPurchaseState::Unaffordable { price: cost }
    }
}

/// Wrap-around index stepping for the buy showroom carousel.
pub fn carousel_step(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let len_i = len as isize;
    let cur = (current % len) as isize;
    ((cur + delta).rem_euclid(len_i)) as usize
}

/// Return `(prev_index, next_index)` with wrap-around for the showroom side previews.
pub fn carousel_neighbors(current: usize, len: usize) -> Option<(usize, usize)> {
    if len == 0 {
        return None;
    }
    Some((
        carousel_step(current, -1, len),
        carousel_step(current, 1, len),
    ))
}

/// Vehicle candidate evaluated when building the mechanic's dialogue options.
#[derive(Clone, Debug, PartialEq)]
pub struct MechanicVehicleCandidate {
    pub slot_id: String,
    pub name: String,
    pub owner: VehicleOwner,
    pub distance: f32,
}

/// One dialogue line in the Novac mechanic's root conversation menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MechanicDialogueOption {
    pub id: String,
    pub label: String,
    pub is_goodbye: bool,
}

/// Build the mechanic's dialogue menu choices:
/// 1. `"Can I buy a vehicle?"`
/// 2. One `"My <vehicle name> needs some work"` line per player/co-op-owned vehicle within `park_radius`
/// 3. `"Where can I find fuel?"`
/// 4. `"Goodbye"`
pub fn build_mechanic_dialogue_options(
    vehicles: &[MechanicVehicleCandidate],
    park_radius: f32,
) -> Vec<MechanicDialogueOption> {
    let mut out = Vec::with_capacity(vehicles.len() + 3);
    out.push(MechanicDialogueOption {
        id: "buy_vehicle".into(),
        label: "Can I buy a vehicle?".into(),
        is_goodbye: false,
    });
    for v in vehicles {
        if v.owner.is_player_owned() && v.distance.is_finite() && v.distance <= park_radius {
            out.push(MechanicDialogueOption {
                id: format!("work:{}", v.slot_id),
                label: format!("My {} needs some work", v.name),
                is_goodbye: false,
            });
        }
    }
    out.push(MechanicDialogueOption {
        id: "ask_fuel".into(),
        label: "Where can I find fuel?".into(),
        is_goodbye: false,
    });
    out.push(MechanicDialogueOption {
        id: "goodbye".into(),
        label: "Goodbye".into(),
        is_goodbye: true,
    });
    out
}

/// Output pose of [`BobbleSpring`] on the `bobble_head` neck pivot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BobblePose {
    /// Pitch tilt angle in radians (fore/aft nod driven by longitudinal acceleration + bumps).
    pub pitch_rad: f32,
    /// Roll tilt angle in radians (side-to-side sway driven by lateral acceleration).
    pub roll_rad: f32,
    /// Vertical neck spring compression/bounce in metres (driven by vertical bumps).
    pub bounce_m: f32,
}

/// Damped harmonic spring on a bobblehead's neck pivot driven by chassis acceleration.
///
/// Natural frequency ~2.5 Hz, light damping (`zeta = 0.12`), tilt clamped to ±25 degrees.
#[derive(Clone, Copy, Debug)]
pub struct BobbleSpring {
    pub freq_hz: f32,
    pub zeta: f32,
    pub max_angle_rad: f32,
    /// Current fore/aft pitch angle (rad) and angular velocity (rad/s).
    pub pitch: f32,
    pub pitch_vel: f32,
    /// Current side-to-side roll angle (rad) and angular velocity (rad/s).
    pub roll: f32,
    pub roll_vel: f32,
    /// Current vertical bounce offset (m) and vertical velocity (m/s).
    pub bounce: f32,
    pub bounce_vel: f32,
}

impl Default for BobbleSpring {
    fn default() -> Self {
        Self::new(BOBBLE_FREQ_HZ, BOBBLE_ZETA, BOBBLE_MAX_ANGLE_DEG)
    }
}

impl BobbleSpring {
    pub fn new(freq_hz: f32, zeta: f32, max_angle_deg: f32) -> Self {
        Self {
            freq_hz: freq_hz.max(0.1),
            zeta: zeta.clamp(0.01, 2.0),
            max_angle_rad: max_angle_deg.clamp(1.0, 80.0).to_radians(),
            pitch: 0.0,
            pitch_vel: 0.0,
            roll: 0.0,
            roll_vel: 0.0,
            bounce: 0.0,
            bounce_vel: 0.0,
        }
    }

    /// Step the spring by `dt` seconds given chassis-local linear acceleration in m/s²:
    /// `[a_lat_right, a_long_fwd, a_vert_up]`.
    pub fn step(&mut self, local_accel_mps2: [f32; 3], dt: f32) -> BobblePose {
        if !dt.is_finite() || dt <= 0.0 {
            return self.pose();
        }
        let dt = dt.min(0.1);
        let ax = if local_accel_mps2[0].is_finite() {
            local_accel_mps2[0].clamp(-60.0, 60.0)
        } else {
            0.0
        };
        let ay = if local_accel_mps2[1].is_finite() {
            local_accel_mps2[1].clamp(-60.0, 60.0)
        } else {
            0.0
        };
        let az = if local_accel_mps2[2].is_finite() {
            local_accel_mps2[2].clamp(-60.0, 60.0)
        } else {
            0.0
        };

        let omega = 2.0 * PI * self.freq_hz;
        let k = omega * omega;
        let c = 2.0 * self.zeta * omega;

        // Coupling gains from chassis acceleration (m/s²) to neck angular acceleration (rad/s²).
        // Inertial lag: forward acceleration (+ay) pitches head back (-pitch), braking (-ay)
        // nods head forward (+pitch); right accel (+ax) tilts head left (-roll); vertical bumps
        // drive vertical bounce and a subtle nod kick.
        const ANG_COUPLING: f32 = 6.5;
        const VERT_PITCH_COUPLING: f32 = 2.2;
        const VERT_BOUNCE_COUPLING: f32 = 0.015;

        let drive_pitch = -ay * ANG_COUPLING - az * VERT_PITCH_COUPLING;
        let drive_roll = -ax * ANG_COUPLING;
        let drive_bounce = -az * VERT_BOUNCE_COUPLING;

        // Sub-step at <= 1/120 s for unconditional stability with low damping.
        let steps = ((dt / (1.0 / 120.0)).ceil() as u32).clamp(1, 16);
        let h = dt / (steps as f32);
        let max_a = self.max_angle_rad;

        for _ in 0..steps {
            let acc_p = drive_pitch - k * self.pitch - c * self.pitch_vel;
            self.pitch_vel += acc_p * h;
            self.pitch += self.pitch_vel * h;
            if self.pitch > max_a {
                self.pitch = max_a;
                if self.pitch_vel > 0.0 {
                    self.pitch_vel *= -0.25;
                }
            } else if self.pitch < -max_a {
                self.pitch = -max_a;
                if self.pitch_vel < 0.0 {
                    self.pitch_vel *= -0.25;
                }
            }

            let acc_r = drive_roll - k * self.roll - c * self.roll_vel;
            self.roll_vel += acc_r * h;
            self.roll += self.roll_vel * h;
            if self.roll > max_a {
                self.roll = max_a;
                if self.roll_vel > 0.0 {
                    self.roll_vel *= -0.25;
                }
            } else if self.roll < -max_a {
                self.roll = -max_a;
                if self.roll_vel < 0.0 {
                    self.roll_vel *= -0.25;
                }
            }

            // Combined tilt magnitude clamp so diagonal bumps/turns never exceed max_angle_rad.
            let mag = self.pitch.hypot(self.roll);
            if mag > max_a && mag > 1e-6 {
                let s = max_a / mag;
                self.pitch *= s;
                self.roll *= s;
            }

            let acc_b = drive_bounce - (k * 1.44) * self.bounce - (c * 1.2) * self.bounce_vel;
            self.bounce_vel += acc_b * h;
            self.bounce = (self.bounce + self.bounce_vel * h).clamp(-BOBBLE_MAX_BOUNCE_M, BOBBLE_MAX_BOUNCE_M);
        }

        self.pose()
    }

    pub fn pose(&self) -> BobblePose {
        BobblePose {
            pitch_rad: self.pitch,
            roll_rad: self.roll,
            bounce_m: self.bounce,
        }
    }

    /// Total tilt angle magnitude in degrees.
    pub fn tilt_deg(&self) -> f32 {
        self.pitch.hypot(self.roll).to_degrees()
    }
}

/// Customization state for one live vehicle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VehicleCustomRecord {
    pub owner: VehicleOwner,
    pub engine_stage: u8,
    pub armor_tier: u8,
    pub storage_tier: u8,
    pub bobble_asset: Option<String>,
    pub bobble_marker: Option<String>,
    pub paint: Option<VehiclePaintSpec>,
}

/// Runtime registry of vehicle ownership, upgrades, attachments, and paint across all vehicles
/// (both Phase 2D cars and `RideMesh` motorcycles, plus live `Preview3d` showroom models).
#[derive(Resource, Default, Clone, Debug)]
pub struct VehicleCustomState {
    by_token: BTreeMap<u64, VehicleCustomRecord>,
    by_key: BTreeMap<String, VehicleCustomRecord>,
    preview_paints: BTreeMap<(String, String), Option<VehiclePaintSpec>>,
}

impl VehicleCustomState {
    pub fn set_by_token(&mut self, token: u64, record: VehicleCustomRecord) {
        self.by_token.insert(token, record);
    }

    pub fn set_by_key(&mut self, key: String, record: VehicleCustomRecord) {
        self.by_key.insert(key, record);
    }

    pub fn set_paint_by_token(&mut self, token: u64, paint: Option<VehiclePaintSpec>) {
        self.by_token.entry(token).or_default().paint = paint;
    }

    pub fn set_paint_by_key(&mut self, key: String, paint: Option<VehiclePaintSpec>) {
        self.by_key.entry(key).or_default().paint = paint;
    }

    pub fn set_preview_paint(
        &mut self,
        panel_key: String,
        widget_id: String,
        paint: Option<VehiclePaintSpec>,
    ) {
        self.preview_paints.insert((panel_key, widget_id), paint);
    }

    pub fn preview_paints(&self) -> &BTreeMap<(String, String), Option<VehiclePaintSpec>> {
        &self.preview_paints
    }

    pub fn get_by_token(&self, token: u64) -> Option<&VehicleCustomRecord> {
        self.by_token.get(&token)
    }

    pub fn get_by_key(&self, key: &str) -> Option<&VehicleCustomRecord> {
        self.by_key.get(key)
    }

    pub fn clear(&mut self) {
        self.by_token.clear();
        self.by_key.clear();
        self.preview_paints.clear();
    }
}

/// Drain `Game::vehicle_custom_cmds` and `Game::vehicle_paint_cmds` from code mods into
/// [`VehicleCustomState`] and [`crate::codemod_p2d::Phase2dBridge`].
fn sync_vehicle_custom_cmds(
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut custom: ResMut<VehicleCustomState>,
    bridge2d: Option<Res<crate::codemod_p2d::Phase2dBridge>>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
        return;
    };
    if !rt.game.vehicle_custom_cmds.is_empty() {
        let cmds = std::mem::take(&mut rt.game.vehicle_custom_cmds);
        for cmd in cmds {
            let owner = VehicleOwner::parse(&cmd.owner_kind, cmd.owner_id);
            let stage = cmd.engine_stage.min(ENGINE_STAGE_MAX);
            let armor_tier = cmd.armor_tier.min(ARMOR_TIER_MAX);
            let storage_tier = cmd.storage_tier.min(STORAGE_TIER_MAX);
            let bobble_asset = (!cmd.bobble_asset.trim().is_empty()).then(|| cmd.bobble_asset.clone());
            let bobble_marker = (!cmd.bobble_marker.trim().is_empty()).then(|| cmd.bobble_marker.clone());
            if let Some(raw_tok) = cmd.target.strip_prefix("handle:") {
                if let Ok(tok_u64) = raw_tok.trim().parse::<u64>() {
                    let prev_paint = custom.get_by_token(tok_u64).and_then(|r| r.paint.clone());
                    let record = VehicleCustomRecord {
                        owner,
                        engine_stage: stage,
                        armor_tier,
                        storage_tier,
                        bobble_asset: bobble_asset.clone(),
                        bobble_marker: bobble_marker.clone(),
                        paint: prev_paint,
                    };
                    custom.set_by_token(tok_u64, record);
                    if let (Some(b2d), Some(tok)) = (bridge2d.as_deref(), HandleToken::new(tok_u64)) {
                        b2d.set_vehicle_customization(
                            tok,
                            crate::codemod_p2d::VehicleCustomization {
                                owner,
                                engine_stage: stage,
                                armor_tier,
                                storage_tier,
                                bobble_asset,
                                bobble_marker,
                            },
                        );
                    }
                }
            } else if let Some(key) = cmd.target.strip_prefix("key:") {
                let k = key.trim().to_owned();
                if !k.is_empty() {
                    let prev_paint = custom.get_by_key(&k).and_then(|r| r.paint.clone());
                    let record = VehicleCustomRecord {
                        owner,
                        engine_stage: stage,
                        armor_tier,
                        storage_tier,
                        bobble_asset: bobble_asset.clone(),
                        bobble_marker: bobble_marker.clone(),
                        paint: prev_paint,
                    };
                    custom.set_by_key(k.clone(), record);
                    if let Some(b2d) = bridge2d.as_deref() {
                        b2d.set_vehicle_customization_by_key(
                            &k,
                            crate::codemod_p2d::VehicleCustomization {
                                owner,
                                engine_stage: stage,
                                armor_tier,
                                storage_tier,
                                bobble_asset,
                                bobble_marker,
                            },
                        );
                    }
                }
            }
        }
    }

    if !rt.game.vehicle_paint_cmds.is_empty() {
        let pcmds = std::mem::take(&mut rt.game.vehicle_paint_cmds);
        for cmd in pcmds {
            info!(
                "vehicle_paint: cmd target={} color={:?} stage={} material={:?} dir={:?}",
                cmd.target, cmd.color, cmd.stage, cmd.material, cmd.dir
            );
            let color_trim = cmd.color.trim();
            let clear_paint = color_trim.is_empty()
                || color_trim.eq_ignore_ascii_case("off")
                || color_trim.eq_ignore_ascii_case("none")
                || color_trim.eq_ignore_ascii_case("clear")
                || color_trim.eq_ignore_ascii_case("default")
                || cmd.stage == 0;
            let paint = if clear_paint {
                None
            } else {
                match parse_paint_color(color_trim) {
                    Ok(rgb) => Some(VehiclePaintSpec::new(
                        rgb,
                        cmd.stage,
                        Some(&cmd.material),
                        Some(&cmd.dir),
                    )),
                    Err(err) => {
                        warn!("vehicle_paint: ignoring invalid color {:?}: {err}", cmd.color);
                        continue;
                    }
                }
            };
            if let Some(raw_tok) = cmd.target.strip_prefix("handle:") {
                if let Ok(tok_u64) = raw_tok.trim().parse::<u64>() {
                    custom.set_paint_by_token(tok_u64, paint.clone());
                    if let (Some(b2d), Some(tok)) = (bridge2d.as_deref(), HandleToken::new(tok_u64)) {
                        b2d.set_vehicle_paint(tok, paint);
                    }
                }
            } else if let Some(key) = cmd.target.strip_prefix("key:") {
                let k = key.trim().to_owned();
                if !k.is_empty() {
                    custom.set_paint_by_key(k.clone(), paint.clone());
                    if let Some(b2d) = bridge2d.as_deref() {
                        b2d.set_vehicle_paint_by_key(&k, paint);
                    }
                }
            } else if let Some(rest) = cmd.target.strip_prefix("preview:") {
                if let Some((panel_key, widget_id)) = rest.split_once(':') {
                    let pk = panel_key.trim();
                    let wid = widget_id.trim();
                    if !pk.is_empty() && !wid.is_empty() {
                        custom.set_preview_paint(pk.to_owned(), wid.to_owned(), paint);
                    }
                }
            }
        }
    }
}

pub struct VehicleCustomPlugin;

impl Plugin for VehicleCustomPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VehicleCustomState>().add_systems(
            Update,
            // Scripts already runs after Input, so this cannot also be before Input.
            sync_vehicle_custom_cmds.after(crate::PlaySet::Scripts),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_table_values_and_lookup() {
        let p = DEFAULT_SHOP_PRICES;
        assert_eq!(p.bike, 1500);
        assert_eq!(p.truck, 3500);
        assert_eq!(p.highwayman, 5000);
        assert_eq!(p.engine_stage_1, 750);
        assert_eq!(p.engine_stage_2, 1500);
        assert_eq!(p.bobblehead, 250);

        assert_eq!(p.vehicle_price("bike"), Some(1500));
        assert_eq!(p.vehicle_price("truck"), Some(3500));
        assert_eq!(p.vehicle_price("Highwayman"), Some(5000));
        assert_eq!(p.vehicle_price("vertibird"), None);

        assert_eq!(p.engine_stage_price(0), None);
        assert_eq!(p.engine_stage_price(1), Some(750));
        assert_eq!(p.engine_stage_price(2), Some(1500));
        assert_eq!(p.engine_stage_price(3), None);
    }

    #[test]
    fn upgrade_math_stages_for_cars_and_bikes() {
        assert_eq!(engine_upgrade_multipliers(0), (1.0, 1.0));
        assert_eq!(engine_upgrade_multipliers(1), (1.12, 1.10));
        assert_eq!(engine_upgrade_multipliers(2), (1.25, 1.20));
        // Clamped past max stage.
        assert_eq!(engine_upgrade_multipliers(5), (1.25, 1.20));

        let base = PhysVehicleTuning {
            engine_force: 15_500.0,
            max_speed_units: 35.0 * 70.0,
            ..PhysVehicleTuning::default()
        };
        let s1 = apply_engine_upgrade_tuning(base, 1);
        assert!((s1.max_speed_units - base.max_speed_units * 1.12).abs() < 1e-3);
        assert!((s1.engine_force - base.engine_force * 1.10).abs() < 1e-3);

        let s2 = apply_engine_upgrade_tuning(base, 2);
        assert!((s2.max_speed_units - base.max_speed_units * 1.25).abs() < 1e-3);
        assert!((s2.engine_force - base.engine_force * 1.20).abs() < 1e-3);

        let (b1_spd, b1_acc) = apply_bike_engine_upgrade(700.0, 1400.0, 1);
        assert!((b1_spd - 784.0).abs() < 1e-3);
        assert!((b1_acc - 1540.0).abs() < 1e-3);

        let (b2_spd, b2_acc) = apply_bike_engine_upgrade(700.0, 1400.0, 2);
        assert!((b2_spd - 875.0).abs() < 1e-3);
        assert!((b2_acc - 1680.0).abs() < 1e-3);
    }

    #[test]
    fn ownership_steal_decision_matrix() {
        // Unowned is free for everyone.
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::None, None, false),
            StealDecision::Free
        );
        // Player-owned is free for solo player and co-op party.
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::Player, None, false),
            StealDecision::Free
        );
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::Player, Some(2), true),
            StealDecision::Free
        );
        // Co-op player owned is free for that peer and their co-op party.
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::CoopPlayer(2), Some(2), true),
            StealDecision::Free
        );
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::CoopPlayer(2), Some(1), true),
            StealDecision::Free
        );
        // NPC-owned triggers steal against that NPC.
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::Npc(0x000B_88E4), None, false),
            StealDecision::Steal {
                victim: 0x000B_88E4
            }
        );
        // Faction-owned triggers steal against that faction.
        assert_eq!(
            decide_vehicle_entry(VehicleOwner::Faction(0x000B_B9E8), Some(1), true),
            StealDecision::Steal {
                victim: 0x000B_B9E8
            }
        );
    }

    #[test]
    fn bobble_spring_wobbles_clamps_25_deg_and_settles() {
        let mut spring = BobbleSpring::default();
        assert_eq!(spring.freq_hz, 2.5);
        assert!((spring.zeta - 0.12).abs() < 1e-6);

        // Hard braking + sharp turn + bump excites pitch, roll, and bounce.
        let mut peak_deg = 0.0_f32;
        for _ in 0..12 {
            spring.step([12.0, -14.0, 9.0], 1.0 / 60.0);
            peak_deg = peak_deg.max(spring.tilt_deg());
        }
        assert!(peak_deg > 5.0, "expected noticeable wobble, got {peak_deg:.2} deg");
        assert!(
            peak_deg <= BOBBLE_MAX_ANGLE_DEG + 0.05,
            "tilt exceeded 25 deg clamp: {peak_deg:.2}"
        );

        // Extreme acceleration must still clamp cleanly within 25 degrees.
        for _ in 0..30 {
            spring.step([50.0, -50.0, 40.0], 1.0 / 60.0);
            assert!(
                spring.tilt_deg() <= BOBBLE_MAX_ANGLE_DEG + 0.05,
                "extreme accel exceeded 25 deg clamp: {:.2}",
                spring.tilt_deg()
            );
        }

        // With zero chassis acceleration, light damping (zeta = 0.12 at 2.5 Hz => tau ~ 0.53 s)
        // oscillates and settles near 0 within 4 seconds.
        let mut sign_changes = 0u32;
        let mut prev_sign = spring.pitch.signum();
        for _ in 0..240 {
            spring.step([0.0, 0.0, 0.0], 1.0 / 60.0);
            let s = spring.pitch.signum();
            if s != 0.0 && prev_sign != 0.0 && s != prev_sign {
                sign_changes += 1;
            }
            if s != 0.0 {
                prev_sign = s;
            }
        }
        assert!(
            sign_changes >= 4,
            "lightly damped 2.5 Hz spring should visibly oscillate, got {sign_changes} crossings"
        );
        assert!(
            spring.tilt_deg() < 0.5,
            "spring should settle near rest after 4 s, got {:.3} deg",
            spring.tilt_deg()
        );
        assert!(
            spring.bounce.abs() < 0.0005,
            "vertical bounce should settle near rest, got {:.5} m",
            spring.bounce
        );
    }

    #[test]
    fn parse_paint_color_hex_rgb_and_named_palette() {
        // Hex with and without leading '#', mixed case.
        assert_eq!(parse_paint_color("#A4352F"), Ok([164, 53, 47]));
        assert_eq!(parse_paint_color("457177"), Ok([69, 113, 119]));
        assert_eq!(parse_paint_color("  #00ff0a "), Ok([0, 255, 10]));

        // Comma-separated RGB.
        assert_eq!(parse_paint_color("164,53,47"), Ok([164, 53, 47]));
        assert_eq!(parse_paint_color(" 213 , 211 , 202 "), Ok([213, 211, 202]));
        assert_eq!(parse_paint_color("0,0,0"), Ok([0, 0, 0]));
        assert_eq!(parse_paint_color("255,255,255"), Ok([255, 255, 255]));

        // Named palette entries from recolor.py (case, space, hyphen normalization + teal alias).
        assert_eq!(parse_paint_color("teal"), Ok([69, 113, 119]));
        assert_eq!(parse_paint_color("CYAN"), Ok([69, 113, 119]));
        assert_eq!(parse_paint_color("light blue"), Ok([104, 160, 188]));
        assert_eq!(parse_paint_color("Light-Gray"), Ok([153, 155, 150]));
        assert_eq!(parse_paint_color("red"), Ok([164, 53, 47]));
        assert_eq!(parse_paint_color("black"), Ok([33, 35, 37]));

        // Invalid inputs rejected.
        assert!(parse_paint_color("").is_err());
        assert!(parse_paint_color("#12345").is_err());
        assert!(parse_paint_color("#GGGGGG").is_err());
        assert!(parse_paint_color("256,0,0").is_err());
        assert!(parse_paint_color("10,20").is_err());
        assert!(parse_paint_color("chartreuse").is_err());
    }

    #[test]
    fn parse_paint_stage_and_dir_normalization() {
        assert_eq!(parse_paint_stage("1"), Ok(1));
        assert_eq!(parse_paint_stage("light"), Ok(1));
        assert_eq!(parse_paint_stage("02_used"), Ok(2));
        assert_eq!(parse_paint_stage("WEATHERED"), Ok(3));
        assert_eq!(parse_paint_stage("4"), Ok(4));
        assert_eq!(parse_paint_stage("heavy"), Ok(4));
        assert!(parse_paint_stage("0").is_err());
        assert!(parse_paint_stage("5").is_err());
        assert!(parse_paint_stage("pristine").is_err());

        assert_eq!(paint_stage_name(0), None);
        assert_eq!(paint_stage_name(1), Some("01_light"));
        assert_eq!(paint_stage_name(2), Some("02_used"));
        assert_eq!(paint_stage_name(3), Some("03_weathered"));
        assert_eq!(paint_stage_name(4), Some("04_heavy"));
        assert_eq!(paint_stage_name(5), None);

        assert_eq!(normalize_paint_dir("textures-paint"), "assets/textures-paint");
        assert_eq!(normalize_paint_dir("/assets\\textures-paint/"), "assets/textures-paint");
        assert_eq!(normalize_paint_dir(""), DEFAULT_PAINT_DIR);
    }

    #[test]
    fn armor_and_storage_upgrade_stats() {
        let s0 = armor_tier_stats(0);
        let s1 = armor_tier_stats(1);
        let s2 = armor_tier_stats(2);
        let s3 = armor_tier_stats(3);
        assert!(s0.health_mult < s1.health_mult && s1.health_mult < s2.health_mult && s2.health_mult < s3.health_mult);
        assert!(s0.damage_resist < s1.damage_resist && s1.damage_resist < s2.damage_resist && s2.damage_resist < s3.damage_resist);
        // Heavier armor trades off slightly slower acceleration and higher mass.
        assert!(s0.accel_mult > s1.accel_mult && s1.accel_mult > s2.accel_mult && s2.accel_mult > s3.accel_mult);
        assert!(s0.mass_mult < s1.mass_mult && s1.mass_mult < s2.mass_mult && s2.mass_mult < s3.mass_mult);

        assert!((apply_armor_damage_reduction(100.0, 0) - 100.0).abs() < 1e-4);
        assert!((apply_armor_damage_reduction(100.0, 1) - 85.0).abs() < 1e-4);
        assert!((apply_armor_damage_reduction(100.0, 2) - 70.0).abs() < 1e-4);
        assert!((apply_armor_damage_reduction(100.0, 3) - 55.0).abs() < 1e-4);
        assert_eq!(apply_armor_damage_reduction(-5.0, 2), 0.0);

        let base = PhysVehicleTuning {
            engine_force: 15_000.0,
            max_speed_units: 2450.0,
            ..PhysVehicleTuning::default()
        };
        let tuned = apply_vehicle_upgrade_tuning(base, 2, 3);
        assert!((tuned.max_speed_units - base.max_speed_units * 1.25).abs() < 1e-2);
        assert!((tuned.engine_force - base.engine_force * 1.20 * 0.85).abs() < 1e-2);

        let (bspd, bacc) = apply_bike_upgrades(700.0, 1000.0, 1, 2);
        assert!((bspd - 700.0 * 1.12).abs() < 1e-3);
        assert!((bacc - 1000.0 * 1.10 * 0.91).abs() < 1e-3);

        assert_eq!(effective_trunk_capacity(350.0, 0), 350.0);
        assert_eq!(effective_trunk_capacity(350.0, 1), 450.0);
        assert_eq!(effective_trunk_capacity(350.0, 2), 600.0);
        assert_eq!(effective_trunk_capacity(350.0, 3), 800.0);
    }

    #[test]
    fn tier_pricing_ownership_and_caps_checks() {
        let p = DEFAULT_SHOP_PRICES;
        // Armor tiers (Light / Medium / Heavy)
        assert_eq!(p.armor_tier_price(0), None);
        assert_eq!(p.armor_tier_price(1), Some(600));
        assert_eq!(p.armor_tier_price(2), Some(1200));
        assert_eq!(p.armor_tier_price(3), Some(2200));
        assert_eq!(p.armor_tier_price(4), None);

        // Storage tiers (Small / Medium / Large)
        assert_eq!(p.storage_tier_price(0), None);
        assert_eq!(p.storage_tier_price(1), Some(400));
        assert_eq!(p.storage_tier_price(2), Some(900));
        assert_eq!(p.storage_tier_price(3), Some(1600));
        assert_eq!(p.storage_tier_price(4), None);

        // Owned tier always reports Owned regardless of caps.
        assert_eq!(
            evaluate_tier_purchase(2, 1, p.armor_tier_price(1), 0),
            TierPurchaseState::Owned
        );
        assert_eq!(
            evaluate_tier_purchase(2, 2, p.armor_tier_price(2), 0),
            TierPurchaseState::Owned
        );

        // Higher tier with sufficient caps is Available; short by 1 cap is Unaffordable.
        assert_eq!(
            evaluate_tier_purchase(2, 3, p.armor_tier_price(3), 2200),
            TierPurchaseState::Available { price: 2200 }
        );
        assert_eq!(
            evaluate_tier_purchase(2, 3, p.armor_tier_price(3), 2199),
            TierPurchaseState::Unaffordable { price: 2200 }
        );

        // Invalid tier or missing price.
        assert_eq!(
            evaluate_tier_purchase(0, 0, Some(100), 9999),
            TierPurchaseState::Invalid
        );
        assert_eq!(
            evaluate_tier_purchase(0, 4, p.armor_tier_price(4), 9999),
            TierPurchaseState::Invalid
        );
    }

    #[test]
    fn carousel_wrap_around_steps_and_neighbors() {
        assert_eq!(carousel_step(0, -1, 3), 2);
        assert_eq!(carousel_step(2, 1, 3), 0);
        assert_eq!(carousel_step(1, -1, 3), 0);
        assert_eq!(carousel_step(1, 1, 3), 2);
        assert_eq!(carousel_step(0, -4, 3), 2);
        assert_eq!(carousel_step(0, 5, 3), 2);
        assert_eq!(carousel_step(0, 1, 0), 0);

        assert_eq!(carousel_neighbors(0, 3), Some((2, 1)));
        assert_eq!(carousel_neighbors(1, 3), Some((0, 2)));
        assert_eq!(carousel_neighbors(2, 3), Some((1, 0)));
        assert_eq!(carousel_neighbors(0, 1), Some((0, 0)));
        assert_eq!(carousel_neighbors(0, 0), None);
    }

    #[test]
    fn mechanic_dialogue_options_only_include_owned_vehicles_in_range() {
        let candidates = vec![
            MechanicVehicleCandidate {
                slot_id: "novac_truck".into(),
                name: "Corvega Pickup".into(),
                owner: VehicleOwner::Player,
                distance: 420.0,
            },
            MechanicVehicleCandidate {
                slot_id: "novac_highwayman".into(),
                name: "Highwayman".into(),
                owner: VehicleOwner::Npc(0x000B_88E4),
                distance: 300.0,
            },
            MechanicVehicleCandidate {
                slot_id: "novac_bike".into(),
                name: "Motorcycle".into(),
                owner: VehicleOwner::CoopPlayer(2),
                distance: 1800.0, // right on boundary -> included
            },
            MechanicVehicleCandidate {
                slot_id: "far_bike".into(),
                name: "Far Bike".into(),
                owner: VehicleOwner::Player,
                distance: 1801.0, // out of range -> excluded
            },
            MechanicVehicleCandidate {
                slot_id: "free_car".into(),
                name: "Unowned Car".into(),
                owner: VehicleOwner::None,
                distance: 100.0, // unowned -> excluded
            },
        ];

        let opts = build_mechanic_dialogue_options(&candidates, 1800.0);
        let labels: Vec<&str> = opts.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Can I buy a vehicle?",
                "My Corvega Pickup needs some work",
                "My Motorcycle needs some work",
                "Where can I find fuel?",
                "Goodbye",
            ]
        );
        assert_eq!(opts[1].id, "work:novac_truck");
        assert_eq!(opts[2].id, "work:novac_bike");
        assert!(!opts[0].is_goodbye);
        assert!(opts.last().unwrap().is_goodbye);

        // When no owned vehicles are in range, only buy, fuel, and goodbye appear.
        let none_opts = build_mechanic_dialogue_options(&candidates[1..2], 1800.0);
        let none_labels: Vec<&str> = none_opts.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(
            none_labels,
            vec![
                "Can I buy a vehicle?",
                "Where can I find fuel?",
                "Goodbye",
            ]
        );
    }
}
