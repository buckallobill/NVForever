//! Vehicle-vs-actor impact resolution (cars, trucks, and the kinematic motorcycle).
//!
//! Computes impact kinetic energy `E = 0.5 * m_vehicle * v_rel^2`, scales effective
//! energy by creature mass class so heavy creatures (e.g. deathclaws) shrug off hits
//! that kill light creatures (e.g. geckos), classifies into low / medium / high / top
//! bands, applies damage + vanilla assault/crime via [`crate::combat::apply_hit`],
//! triggers knockback/stagger, knockdown/ragdoll launch, and seeded dismemberment/gore
//! through [`crate::dismember::Dismemberment`], and applies momentum exchange + jolt
//! back to the striking vehicle.

use std::collections::HashMap;

use bevy::prelude::*;
use fnv_combat::data::BodyPartData;
use fnv_combat::dismember::{Fate, OnHit};
use fnv_combat::rng::SplitMix;
use fnv_game::combat::HitInfo;
use fnv_sim::FormId;

use crate::activate::HudMessage;
use crate::combat::{
    apply_hit, ActorHit, ActorPush, Combat, CombatStats, ForcedHitReaction, HitFeedback, Knockback,
};
use crate::dismember::{Check as DismemberCheck, Dismemberment};
use crate::hitvol::ActorParts;
use crate::phys::PhysState;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;

/// Game units per metre (`PhysParams::default().units_per_metre`).
pub const UNITS_PER_METRE: f32 = 70.0;

/// Reference human mass in kg (baseline for effective impact energy).
pub const HUMAN_MASS_KG: f32 = 80.0;

/// Effective mass of the motorcycle + rider in kg [design].
pub const BIKE_MASS_KG: f32 = 200.0;

/// Minimum relative impact speed (m/s) before an overlap counts as a damaging hit [design].
pub const MIN_IMPACT_SPEED_MPS: f32 = 0.75;

/// Speed ceiling (m/s) below which impacts stay in the Low shove/stagger band [design].
pub const LOW_BAND_SPEED_MPS: f32 = 3.0;

/// Effective energy (J, human-equivalent) thresholds between impact bands [design].
///
/// Calibration:
/// - Bike (200 kg) at 2.5 m/s -> 625 J (Low); at 10 m/s -> 10,000 J (Medium).
/// - Highwayman (1750 kg) at 2.5 m/s -> Low (< 3 m/s); at 5 m/s -> 21,875 J (Medium);
///   at 15 m/s -> 196,875 J (High).
/// - Truck (1900 kg) at 15 m/s -> 213,750 J (High); at 20 m/s -> 380,000 J (Top).
pub const MEDIUM_BAND_ENERGY_J: f32 = 6_000.0;
pub const HIGH_BAND_ENERGY_J: f32 = 180_000.0;
pub const TOP_BAND_ENERGY_J: f32 = 320_000.0;

/// Minimum relative speed (m/s) required for High/Top gore bands [design].
const HIGH_BAND_MIN_SPEED_MPS: f32 = 8.0;

/// Maximum gore probability even at extreme top-band energies (chance, not certainty) [design].
pub const MAX_GORE_CHANCE: f32 = 0.88;

/// Maximum fraction of speed lost in a single momentum exchange (never an instant stop) [design].
pub const MAX_MOMENTUM_LOSS_FRAC: f32 = 0.65;

/// Per `(vehicle, actor)` hit cooldown in seconds so one pass-through doesn't multi-hit [design].
const HIT_COOLDOWN_SECS: f64 = 0.45;

/// Creature / NPC mass classes for impact scaling and momentum exchange [design].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActorMassClass {
    /// Geckos, bloatflies, radroaches, mantises, coyotes, mole rats (~30 kg).
    Tiny,
    /// Humans, ghouls, dogs, medium humanoids (~80 kg).
    Human,
    /// Super mutants, nightkin, yao guai, brahmin, bighorners, protectrons (~220 kg).
    Heavy,
    /// Deathclaws, giant radscorpions, behemoths, sentry bots (~550 kg).
    Massive,
}

impl ActorMassClass {
    /// Nominal mass of this actor class in kg.
    pub const fn mass_kg(self) -> f32 {
        match self {
            Self::Tiny => 30.0,
            Self::Human => HUMAN_MASS_KG,
            Self::Heavy => 220.0,
            Self::Massive => 550.0,
        }
    }

    /// Classify an actor from its creature flag, editor ID, display name, and scale.
    pub fn classify(is_creature: bool, edid: Option<&str>, name: Option<&str>, scale: f32) -> Self {
        let mut combined = String::new();
        if let Some(e) = edid {
            combined.push_str(&e.to_ascii_lowercase());
            combined.push(' ');
        }
        if let Some(n) = name {
            combined.push_str(&n.to_ascii_lowercase());
        }
        let has = |needle: &str| combined.contains(needle);

        if !is_creature {
            if has("supermutant") || has("super mutant") || has("nightkin") {
                return Self::Heavy;
            }
            return Self::Human;
        }

        if has("deathclaw")
            || has("behemoth")
            || has("sentrybot")
            || has("sentry bot")
            || has("giantradscorpion")
            || has("giant radscorpion")
            || has("radscorpionqueen")
            || has("roboscorpion")
            || has("mirelurkqueen")
            || has("legendary")
        {
            return Self::Massive;
        }

        if has("supermutant")
            || has("super mutant")
            || has("nightkin")
            || has("yaoguai")
            || has("yao guai")
            || has("brahmin")
            || has("bighorner")
            || has("centaur")
            || has("lakelurk")
            || has("mirelurk")
            || has("protectron")
            || has("robobrain")
            || has("radscorpion")
            || has("mrhandy")
            || has("mrgutsy")
            || has("mister gutsy")
            || has("mister handy")
            || has("securotron")
            || has("securitron")
        {
            return Self::Heavy;
        }

        if has("gecko")
            || has("bloatfly")
            || has("radroach")
            || has("mantis")
            || has("coyote")
            || has("molerat")
            || has("mole rat")
            || has("barkscorpion")
            || has("bark scorpion")
            || has("cazador")
            || has("pup")
            || has("rat")
            || has("ant")
            || has("dog")
            || has("nightstalker")
        {
            return Self::Tiny;
        }

        if scale >= 1.6 {
            Self::Massive
        } else if scale >= 1.25 {
            Self::Heavy
        } else if scale <= 0.7 {
            Self::Tiny
        } else {
            Self::Human
        }
    }

    /// Effective mass in kg after applying the reference's scale factor.
    pub fn scaled_mass_kg(self, scale: f32) -> f32 {
        let s = if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.5, 2.5)
        } else {
            1.0
        };
        self.mass_kg() * s * s
    }
}

/// Severity band of a vehicle-vs-actor impact [design].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImpactBand {
    /// `< ~3 m/s` or low effective energy: shove + stagger, small damage.
    Low,
    /// Moderate energy: knockdown / ragdoll thrown along vehicle velocity + up, E-scaled damage.
    Medium,
    /// High energy (`> ~15 m/s` car/truck on human): heavy damage, ragdoll launched, rising gore chance.
    High,
    /// Top energy band (e.g. fast truck): extreme damage, high gore chance with body split / gibs.
    Top,
}

impl ImpactBand {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Top => "top",
        }
    }
}

/// Rolled gore outcome for a high-energy impact [design].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GoreOutcome {
    None,
    /// Limb sever or limb explosion.
    Limb,
    /// Top-band torso split / explode into gibs (via the game's whole-body gore path).
    Gib,
}

impl GoreOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Limb => "limb",
            Self::Gib => "gib",
        }
    }
}

/// Full evaluated physical and combat outcome of one vehicle-vs-actor impact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactOutcome {
    /// Relative speed magnitude `|v_vehicle - v_actor|` in m/s.
    pub rel_speed_mps: f32,
    /// Raw impact kinetic energy `E = 0.5 * m_vehicle * v_rel^2` in Joules.
    pub energy_j: f32,
    /// Target-mass-adjusted effective energy `E * (80 / m_target)` in Joules.
    pub effective_energy_j: f32,
    pub band: ImpactBand,
    /// Health damage to deal to the struck actor.
    pub damage: f32,
    /// Horizontal knockback speed (game units/s) for Low-band living shove.
    pub shove_speed_u: f32,
    /// 3D ragdoll / knockdown launch velocity (game units/s) along vehicle velocity + up.
    pub launch_vel_u: [f32; 3],
    /// Probability in `[0, MAX_GORE_CHANCE]` of triggering dismemberment / gore.
    pub gore_chance: f32,
    /// Conditional probability in `[0, 1]` that a gore hit is a full body-split / gib explosion.
    pub gib_share: f32,
    /// Rolled gore outcome (when evaluated with an RNG).
    pub gore: GoreOutcome,
}

/// Momentum-exchange response applied back to the striking vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleMomentumResponse {
    /// Post-impact vehicle velocity in m/s.
    pub new_vel_mps: [f32; 3],
    /// Fractional speed retained in `(0, 1]`.
    pub speed_retention: f32,
    /// Dimensionless jolt intensity in `[0, 1]` for suspension / angular impulse kick.
    pub jolt_intensity: f32,
}

/// Compute raw kinetic energy `E = 0.5 * m * v^2` (Joules).
pub fn impact_energy_j(vehicle_mass_kg: f32, rel_speed_mps: f32) -> f32 {
    if !vehicle_mass_kg.is_finite()
        || !rel_speed_mps.is_finite()
        || vehicle_mass_kg <= 0.0
        || rel_speed_mps <= 0.0
    {
        return 0.0;
    }
    0.5 * vehicle_mass_kg * rel_speed_mps * rel_speed_mps
}

/// Select the impact band from vehicle mass, relative speed (m/s), and target mass (kg).
pub fn select_band(vehicle_mass_kg: f32, rel_speed_mps: f32, target_mass_kg: f32) -> ImpactBand {
    let e = impact_energy_j(vehicle_mass_kg, rel_speed_mps);
    let m_t = target_mass_kg.max(10.0);
    let e_eff = e * (HUMAN_MASS_KG / m_t);
    if rel_speed_mps < LOW_BAND_SPEED_MPS || e_eff < MEDIUM_BAND_ENERGY_J {
        ImpactBand::Low
    } else if e_eff < HIGH_BAND_ENERGY_J || rel_speed_mps < HIGH_BAND_MIN_SPEED_MPS {
        ImpactBand::Medium
    } else if e_eff < TOP_BAND_ENERGY_J {
        ImpactBand::High
    } else {
        ImpactBand::Top
    }
}

/// Compute gore probability and full-gib share for an effective impact energy and band.
pub fn gore_probabilities(band: ImpactBand, effective_energy_j: f32) -> (f32, f32) {
    match band {
        ImpactBand::Low | ImpactBand::Medium => (0.0, 0.0),
        ImpactBand::High => {
            let t = ((effective_energy_j - HIGH_BAND_ENERGY_J)
                / (TOP_BAND_ENERGY_J - HIGH_BAND_ENERGY_J))
                .clamp(0.0, 1.0);
            let gore_chance = 0.25 + 0.40 * t;
            let gib_share = ((effective_energy_j - 260_000.0) / 60_000.0).clamp(0.0, 1.0) * 0.35;
            (gore_chance.min(MAX_GORE_CHANCE), gib_share)
        }
        ImpactBand::Top => {
            let t = ((effective_energy_j - TOP_BAND_ENERGY_J) / 240_000.0).clamp(0.0, 1.0);
            let gore_chance = (0.65 + 0.23 * t).min(MAX_GORE_CHANCE);
            let gib_share = (0.45 + 0.30 * t).clamp(0.0, 0.78);
            (gore_chance, gib_share)
        }
    }
}

/// Roll a [`GoreOutcome`] from two uniform rolls in `[0, 1)`.
pub fn roll_gore(band: ImpactBand, effective_energy_j: f32, r_gore: f32, r_gib: f32) -> GoreOutcome {
    let (gore_chance, gib_share) = gore_probabilities(band, effective_energy_j);
    if gore_chance <= 0.0 || r_gore >= gore_chance {
        return GoreOutcome::None;
    }
    if r_gib < gib_share {
        GoreOutcome::Gib
    } else {
        GoreOutcome::Limb
    }
}

/// Evaluate the full impact outcome for a vehicle hitting an actor.
///
/// Returns `None` if relative speed is below [`MIN_IMPACT_SPEED_MPS`].
pub fn evaluate_impact(
    vehicle_mass_kg: f32,
    vehicle_vel_mps: [f32; 3],
    actor_vel_mps: [f32; 3],
    target_mass_kg: f32,
    rng: &mut SplitMix,
) -> Option<ImpactOutcome> {
    let rel = [
        vehicle_vel_mps[0] - actor_vel_mps[0],
        vehicle_vel_mps[1] - actor_vel_mps[1],
        vehicle_vel_mps[2] - actor_vel_mps[2],
    ];
    let rel_speed_mps = (rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2]).sqrt();
    if !rel_speed_mps.is_finite() || rel_speed_mps < MIN_IMPACT_SPEED_MPS {
        return None;
    }

    let energy_j = impact_energy_j(vehicle_mass_kg, rel_speed_mps);
    let m_t = target_mass_kg.max(10.0);
    let effective_energy_j = energy_j * (HUMAN_MASS_KG / m_t);
    let band = select_band(vehicle_mass_kg, rel_speed_mps, m_t);

    let damage = match band {
        ImpactBand::Low => {
            let t = (effective_energy_j / MEDIUM_BAND_ENERGY_J).clamp(0.0, 1.0);
            2.0 + 10.0 * t
        }
        ImpactBand::Medium => {
            let t = ((effective_energy_j - MEDIUM_BAND_ENERGY_J).max(0.0)
                / (HIGH_BAND_ENERGY_J - MEDIUM_BAND_ENERGY_J))
                .clamp(0.0, 1.0);
            15.0 + 135.0 * t.sqrt()
        }
        ImpactBand::High => {
            let t = ((effective_energy_j - HIGH_BAND_ENERGY_J).max(0.0)
                / (TOP_BAND_ENERGY_J - HIGH_BAND_ENERGY_J))
                .clamp(0.0, 1.0);
            150.0 + 180.0 * t
        }
        ImpactBand::Top => {
            let t = ((effective_energy_j - TOP_BAND_ENERGY_J).max(0.0) / 300_000.0).min(1.5);
            330.0 + 270.0 * t
        }
    };

    // Horizontal unit direction along vehicle relative motion.
    let horiz_len = rel[0].hypot(rel[1]);
    let dir_xy = if horiz_len > 1e-3 {
        [rel[0] / horiz_len, rel[1] / horiz_len]
    } else {
        [0.0, 1.0]
    };

    // Lighter targets fly farther; massive targets resist launch.
    let mass_throw_scale = (HUMAN_MASS_KG / m_t).sqrt().clamp(0.35, 1.5);
    let (shove_speed_u, launch_vel_u) = match band {
        ImpactBand::Low => {
            let shove = (rel_speed_mps * UNITS_PER_METRE * 0.65 * mass_throw_scale).clamp(60.0, 220.0);
            let gentle = [dir_xy[0] * shove, dir_xy[1] * shove, 65.0 * mass_throw_scale];
            (shove, gentle)
        }
        ImpactBand::Medium => {
            let horiz = (rel_speed_mps * UNITS_PER_METRE * 0.95 * mass_throw_scale).clamp(220.0, 950.0);
            let up = (horiz * 0.35).clamp(110.0, 360.0);
            (horiz, [dir_xy[0] * horiz, dir_xy[1] * horiz, up])
        }
        ImpactBand::High => {
            let horiz = (rel_speed_mps * UNITS_PER_METRE * 1.15 * mass_throw_scale).clamp(520.0, 1500.0);
            let up = (horiz * 0.40).clamp(200.0, 520.0);
            (horiz, [dir_xy[0] * horiz, dir_xy[1] * horiz, up])
        }
        ImpactBand::Top => {
            let horiz = (rel_speed_mps * UNITS_PER_METRE * 1.25 * mass_throw_scale).clamp(700.0, 1900.0);
            let up = (horiz * 0.45).clamp(260.0, 640.0);
            (horiz, [dir_xy[0] * horiz, dir_xy[1] * horiz, up])
        }
    };

    let (gore_chance, gib_share) = gore_probabilities(band, effective_energy_j);
    let r_gore = rng.next_f32();
    let r_gib = rng.next_f32();
    let gore = roll_gore(band, effective_energy_j, r_gore, r_gib);

    Some(ImpactOutcome {
        rel_speed_mps,
        energy_j,
        effective_energy_j,
        band,
        damage,
        shove_speed_u,
        launch_vel_u,
        gore_chance,
        gib_share,
        gore,
    })
}

/// Compute vehicle momentum exchange and jolt from hitting an actor of `target_mass_kg`.
///
/// Uses inelastic momentum transfer `dv_v = -(m_a / (m_v + m_a)) * (v_v - v_a)` clamped to
/// [`MAX_MOMENTUM_LOSS_FRAC`] so hitting an actor smoothly slows the vehicle without an
/// unnatural instant stop.
pub fn compute_momentum_exchange(
    vehicle_mass_kg: f32,
    vehicle_vel_mps: [f32; 3],
    actor_vel_mps: [f32; 3],
    target_mass_kg: f32,
) -> VehicleMomentumResponse {
    let m_v = vehicle_mass_kg.max(10.0);
    let m_a = target_mass_kg.max(5.0);
    let loss_frac = (m_a / (m_v + m_a)).clamp(0.01, MAX_MOMENTUM_LOSS_FRAC);
    let rel = [
        vehicle_vel_mps[0] - actor_vel_mps[0],
        vehicle_vel_mps[1] - actor_vel_mps[1],
        vehicle_vel_mps[2] - actor_vel_mps[2],
    ];
    let new_vel_mps = [
        vehicle_vel_mps[0] - rel[0] * loss_frac,
        vehicle_vel_mps[1] - rel[1] * loss_frac,
        vehicle_vel_mps[2] - rel[2] * loss_frac,
    ];
    let v_before = (vehicle_vel_mps[0].powi(2)
        + vehicle_vel_mps[1].powi(2)
        + vehicle_vel_mps[2].powi(2))
    .sqrt();
    let v_after = (new_vel_mps[0].powi(2) + new_vel_mps[1].powi(2) + new_vel_mps[2].powi(2)).sqrt();
    let speed_retention = if v_before > 1e-4 {
        (v_after / v_before).clamp(1.0 - MAX_MOMENTUM_LOSS_FRAC, 1.0)
    } else {
        1.0
    };
    let speed_factor = (v_before / 15.0).clamp(0.15, 1.5);
    let jolt_intensity = (loss_frac * 2.5 * speed_factor).clamp(0.05, 1.0);
    VehicleMomentumResponse {
        new_vel_mps,
        speed_retention,
        jolt_intensity,
    }
}

/// Lightweight body-part descriptor for gore target selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyPartDesc {
    pub index: usize,
    pub location: i32,
    pub severable: bool,
    pub explodable: bool,
}

impl BodyPartDesc {
    fn from_data(data: &BodyPartData) -> Vec<Self> {
        data.parts
            .iter()
            .enumerate()
            .map(|(index, p)| Self {
                index,
                location: p.location(),
                severable: p.severable(),
                explodable: p.explodable(),
            })
            .collect()
    }
}

/// Select the body part index and dismemberment [`Fate`] matching `gore`.
///
/// - [`GoreOutcome::Gib`]: prefers exploding the torso (location `0`), which triggers the
///   engine's whole-body gib explosion (`fnv_combat::dismember::takes_whole_body`). Falls
///   back to an explodable/severable limb if the creature's BPTD has no explodable torso.
/// - [`GoreOutcome::Limb`]: picks a severable or explodable non-torso limb (head, arm, leg)
///   using `pick_roll` in `[0, 1)`.
pub fn select_gore_part(
    parts: &[BodyPartDesc],
    gore: GoreOutcome,
    pick_roll: f32,
) -> Option<(usize, Fate)> {
    match gore {
        GoreOutcome::None => None,
        GoreOutcome::Gib => {
            if let Some(torso) = parts.iter().find(|p| p.location == 0 && p.explodable) {
                return Some((torso.index, Fate::Explode));
            }
            if let Some(torso) = parts.iter().find(|p| p.location == 0 && p.severable) {
                return Some((torso.index, Fate::Sever));
            }
            select_gore_part(parts, GoreOutcome::Limb, pick_roll)
        }
        GoreOutcome::Limb => {
            let candidates: Vec<BodyPartDesc> = parts
                .iter()
                .copied()
                .filter(|p| p.location > 0 && (p.severable || p.explodable))
                .collect();
            if candidates.is_empty() {
                // Fallback to torso if no other severable/explodable limb exists.
                let fallback = parts.iter().find(|p| p.severable || p.explodable)?;
                let fate = if fallback.severable {
                    Fate::Sever
                } else {
                    Fate::Explode
                };
                return Some((fallback.index, fate));
            }
            let r = if pick_roll.is_finite() {
                pick_roll.clamp(0.0, 0.999999)
            } else {
                0.0
            };
            let chosen = candidates[(r * candidates.len() as f32) as usize];
            let fate = if chosen.severable {
                Fate::Sever
            } else {
                Fate::Explode
            };
            Some((chosen.index, fate))
        }
    }
}

/// Format the canonical diagnostic log line for a vehicle-vs-actor impact.
pub fn format_hit_log(
    vehicle_label: &str,
    actor_id: u32,
    rel_speed_mps: f32,
    energy_j: f32,
    band: ImpactBand,
    gore: GoreOutcome,
) -> String {
    format!(
        "mod vehicle hit: {vehicle_label} -> {:08X} speed={rel_speed_mps:.2} E={energy_j:.0} band={} gore={}",
        actor_id,
        band.as_str(),
        gore.as_str(),
    )
}

/// Source identity of a striking vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleHitSource {
    /// Dynamic Phase 2D vehicle identified by its `PhysWorld` vehicle ID.
    PhysVehicle(u32),
    /// Kinematic motorcycle (`crate::codemod_ride`).
    Motorcycle,
}

/// A queued vehicle-vs-actor collision waiting to be resolved in [`crate::combat::CombatSteps`].
#[derive(Clone, Debug)]
pub struct PendingVehicleHit {
    pub source: VehicleHitSource,
    pub vehicle_label: String,
    pub vehicle_mass_kg: f32,
    pub vehicle_vel_mps: [f32; 3],
    pub actor_id: u32,
    pub attacker: Option<FormId>,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

/// Cross-schedule queue fed by kinematic vehicles (the motorcycle in `FixedUpdate`).
#[derive(Resource, Default)]
pub struct VehicleHitQueue {
    pub pending: Vec<PendingVehicleHit>,
}

/// Persistent RNG and per-pair hit cooldowns for vehicle-vs-actor impacts.
#[derive(Resource)]
pub struct VehicleHitState {
    rng: SplitMix,
    cooldowns: HashMap<(VehicleHitSource, u32), f64>,
    elapsed: f64,
}

impl Default for VehicleHitState {
    fn default() -> Self {
        Self {
            rng: SplitMix(0xC4A7_1751),
            cooldowns: HashMap::new(),
            elapsed: 0.0,
        }
    }
}

type VehicleSources<'w> = (
    Option<Res<'w, crate::codemod_p2d::Phase2dBridge>>,
    Option<Res<'w, crate::codemod_p2c::Phase2cBridge>>,
    Option<ResMut<'w, crate::codemod_ride::RideToggle>>,
);

type HitCombatIo<'w> = (
    ResMut<'w, CombatStats>,
    ResMut<'w, HitFeedback>,
    Option<ResMut<'w, HudMessage>>,
    Option<Res<'w, ActorParts>>,
    Option<ResMut<'w, Dismemberment>>,
);

/// The clock, combat settings and hit bookkeeping the vehicle-hit system reads and keeps.
type HitBookkeeping<'w> = (
    Res<'w, Time>,
    Res<'w, Combat>,
    ResMut<'w, VehicleHitState>,
    ResMut<'w, VehicleHitQueue>,
);

/// The physics, simulation and script state the vehicle-hit system works against.
type HitWorld<'w> = (
    Option<ResMut<'w, PhysState>>,
    ResMut<'w, SimState>,
    Option<ResMut<'w, ScriptState>>,
);

type HitMessages<'w> = (
    MessageWriter<'w, ActorHit>,
    MessageWriter<'w, ActorPush>,
    MessageWriter<'w, Knockback>,
    MessageWriter<'w, ForcedHitReaction>,
);

/// Resolve vehicle-vs-actor impacts from both Phase 2D dynamic vehicles and the motorcycle.
///
/// Runs inside [`crate::combat::CombatSteps`] right before [`crate::dismember::resolve`]
/// so any gore / dismemberment checks queued here resolve in the same frame.
pub(crate) fn apply_vehicle_hits(
    (time, combat, mut state, mut queue): HitBookkeeping,
    (mut phys, mut sim, mut script): HitWorld,
    (p2d, p2c, mut ride): VehicleSources,
    (mut stats, mut feedback, mut hud, parts, mut dm): HitCombatIo,
    (mut actor_hits, mut actor_pushes, mut knockbacks, mut forced): HitMessages,
) {
    state.elapsed += f64::from(time.delta_secs().clamp(0.0, 0.25));
    let now = state.elapsed;
    state
        .cooldowns
        .retain(|_, &mut last| now - last < HIT_COOLDOWN_SECS);

    let mut pending = std::mem::take(&mut queue.pending);

    // Pull dynamic Phase 2D vehicle-actor hits from PhysWorld.
    if let Some(p) = phys.as_deref_mut() {
        for raw in p.world.drain_vehicle_actor_hits() {
            let actor_id = p2c
                .as_deref()
                .map(|b| b.resolve_bridge_ref(raw.actor_id))
                .unwrap_or(raw.actor_id);
            let (vehicle_label, mass_kg, driver) = p2d
                .as_deref()
                .and_then(|b| b.vehicle_hit_info(raw.vehicle_id))
                .unwrap_or_else(|| {
                    (
                        format!("vehicle_{:08X}", raw.vehicle_id),
                        raw.vehicle_mass_kg,
                        None,
                    )
                });
            pending.push(PendingVehicleHit {
                source: VehicleHitSource::PhysVehicle(raw.vehicle_id),
                vehicle_label,
                vehicle_mass_kg: mass_kg,
                vehicle_vel_mps: raw.vehicle_vel_mps,
                actor_id,
                attacker: driver.map(FormId),
                point: raw.point,
                normal: raw.normal,
            });
        }
    }

    if pending.is_empty() {
        return;
    }

    for hit in pending {
        let target = FormId(hit.actor_id);
        if target == FormId::PLAYER_REF || !sim.is_actor(hit.actor_id) {
            continue;
        }
        if hit.attacker == Some(target) {
            continue;
        }

        // Deduplicate rapid multi-frame overlaps against the same actor.
        let key = (hit.source, hit.actor_id);
        if state
            .cooldowns
            .get(&key)
            .is_some_and(|&last| now - last < HIT_COOLDOWN_SECS)
        {
            continue;
        }

        // Classify actor mass class from SimState base form and reference scale.
        let is_creature = sim.is_creature(hit.actor_id);
        let scale = sim.ref_scale(hit.actor_id);
        let (edid, base_name) = sim
            .base_of(hit.actor_id)
            .and_then(|base_id| sim.forms.get(base_id))
            .map(|bf| (bf.edid.clone(), bf.name.clone()))
            .unwrap_or((None, None));
        let mass_class =
            ActorMassClass::classify(is_creature, edid.as_deref(), base_name.as_deref(), scale);
        let target_mass_kg = mass_class.scaled_mass_kg(scale);

        let actor_vel_mps = [0.0f32; 3];
        let Some(outcome) = evaluate_impact(
            hit.vehicle_mass_kg,
            hit.vehicle_vel_mps,
            actor_vel_mps,
            target_mass_kg,
            &mut state.rng,
        ) else {
            continue;
        };

        state.cooldowns.insert(key, now);

        // Apply momentum exchange + small jolt back to the striking vehicle.
        let response = compute_momentum_exchange(
            hit.vehicle_mass_kg,
            hit.vehicle_vel_mps,
            actor_vel_mps,
            target_mass_kg,
        );
        match hit.source {
            VehicleHitSource::PhysVehicle(vid) => {
                if let Some(p) = phys.as_deref_mut() {
                    let jolt_scale = response.jolt_intensity * 0.45;
                    let jolt_angvel = [
                        -hit.normal[1] * jolt_scale,
                        hit.normal[0] * jolt_scale,
                        (hit.normal[0] - hit.normal[1]) * jolt_scale * 0.35,
                    ];
                    p.world
                        .apply_vehicle_hit_response(vid, response.new_vel_mps, jolt_angvel);
                }
            }
            VehicleHitSource::Motorcycle => {
                if let Some(r) = ride.as_deref_mut() {
                    r.apply_bike_hit_response(response.speed_retention, response.jolt_intensity);
                }
            }
        }

        // Unit horizontal push direction for hit info, knockback, and dismemberment.
        let v_len = (hit.vehicle_vel_mps[0].powi(2)
            + hit.vehicle_vel_mps[1].powi(2)
            + hit.vehicle_vel_mps[2].powi(2))
        .sqrt();
        let hit_dir = if v_len > 1e-3 {
            [
                hit.vehicle_vel_mps[0] / v_len,
                hit.vehicle_vel_mps[1] / v_len,
                hit.vehicle_vel_mps[2] / v_len,
            ]
        } else {
            [0.0, 1.0, 0.0]
        };

        let was_dead = script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| rt.game.is_dead(target));

        // Apply health damage & vanilla assault/crime via the engine's standard combat path.
        let info = HitInfo {
            attacker: hit.attacker,
            location: 0,
            base_weapon_damage: f64::from(outcome.damage),
            hit_pos: Some(hit.point),
            hit_dir: Some(hit_dir),
            ..HitInfo::default()
        };
        let hit_res = apply_hit(
            script.as_deref_mut(),
            &mut sim,
            target,
            outcome.damage,
            info,
            &mut stats,
            &mut feedback,
            hud.as_deref_mut(),
            &mut actor_hits,
            &[],
            outcome.band == ImpactBand::Low,
            None,
        );

        let died_now = hit_res.as_ref().is_some_and(|r| r.died);
        let is_corpse = was_dead || died_now || hit_res.as_ref().is_some_and(|r| r.corpse);

        // Apply band physical reaction (stagger/shove vs knockdown/ragdoll launch).
        match outcome.band {
            ImpactBand::Low => {
                if !is_corpse {
                    if let Some(kb) =
                        Knockback::of(hit.actor_id, hit_dir, outcome.shove_speed_u, 0.35)
                    {
                        knockbacks.write(kb);
                    }
                    forced.write(ForcedHitReaction {
                        form_id: hit.actor_id,
                        location: 0,
                        by: "vehicle impact",
                    });
                } else {
                    actor_pushes.write(ActorPush {
                        form_id: hit.actor_id,
                        point: hit.point,
                        dv: outcome.launch_vel_u,
                    });
                }
            }
            ImpactBand::Medium | ImpactBand::High | ImpactBand::Top => {
                if !is_corpse {
                    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                        let knocked = with_world(rt, &mut sim, |rt| {
                            rt.game.knock_down(target, hit.attacker, outcome.launch_vel_u)
                        });
                        if !knocked {
                            if let Some(kb) = Knockback::of(
                                hit.actor_id,
                                hit_dir,
                                outcome.shove_speed_u,
                                0.45,
                            ) {
                                knockbacks.write(kb);
                            }
                            forced.write(ForcedHitReaction {
                                form_id: hit.actor_id,
                                location: 0,
                                by: "vehicle impact",
                            });
                        }
                    }
                }
                if is_corpse {
                    actor_pushes.write(ActorPush {
                        form_id: hit.actor_id,
                        point: hit.point,
                        dv: outcome.launch_vel_u,
                    });
                }
            }
        }

        // Apply gore / dismemberment on fatal high-energy impacts or corpse impacts.
        let mut applied_gore = GoreOutcome::None;
        if outcome.gore != GoreOutcome::None && is_corpse {
            if let (Some(parts), Some(dm)) = (parts.as_deref(), dm.as_deref_mut()) {
                if let Some(bptd) = parts
                    .data_of(hit.actor_id)
                    .and_then(|id| combat.forms.body_parts.get(&id))
                {
                    let descs = BodyPartDesc::from_data(bptd);
                    let pick_roll = state.rng.next_f32();
                    if let Some((part_idx, fate)) = select_gore_part(&descs, outcome.gore, pick_roll)
                    {
                        let (overkill, max_health) = hit_res
                            .as_ref()
                            .map(|r| (r.overkill as f32, r.max_health as f32))
                            .unwrap_or((outcome.damage, 100.0));
                        dm.checks.push(DismemberCheck {
                            target,
                            part: part_idx,
                            on_hit: OnHit::Normal,
                            crippled: true,
                            corpse: true,
                            overkill,
                            max_health,
                            by: hit.attacker,
                            point: hit.point,
                            dir: hit_dir,
                            scripted: Some(fate),
                            roll: None,
                        });
                        applied_gore = outcome.gore;
                    }
                }
            }
        }

        info!(
            "{}",
            format_hit_log(
                &hit.vehicle_label,
                hit.actor_id,
                outcome.rel_speed_mps,
                outcome.energy_j,
                outcome.band,
                applied_gore,
            )
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIGHWAYMAN_MASS: f32 = 1750.0;
    const TRUCK_MASS: f32 = 1900.0;

    #[test]
    fn band_selection_scales_with_mass_and_speed() {
        let human = ActorMassClass::Human.mass_kg();
        // Low speed (< 3 m/s) stays in Low band even for a heavy car.
        assert_eq!(select_band(HIGHWAYMAN_MASS, 2.0, human), ImpactBand::Low);
        assert_eq!(select_band(BIKE_MASS_KG, 2.5, human), ImpactBand::Low);

        // Slow car (5 m/s) or brisk bike (10 m/s) on human -> Medium knockdown.
        assert_eq!(select_band(HIGHWAYMAN_MASS, 5.0, human), ImpactBand::Medium);
        assert_eq!(select_band(BIKE_MASS_KG, 10.0, human), ImpactBand::Medium);

        // Fast car (15.5 m/s) on human -> High band; fast truck (20 m/s) -> Top band.
        assert_eq!(select_band(HIGHWAYMAN_MASS, 15.5, human), ImpactBand::High);
        assert_eq!(select_band(TRUCK_MASS, 20.0, human), ImpactBand::Top);

        // Creature mass class: a deathclaw shrugs off what kills a gecko.
        let gecko = ActorMassClass::Tiny.mass_kg();
        let deathclaw = ActorMassClass::Massive.mass_kg();
        let mut rng_g = SplitMix(0x1234);
        let mut rng_d = SplitMix(0x1234);
        let gecko_hit = evaluate_impact(HIGHWAYMAN_MASS, [0.0, 6.0, 0.0], [0.0; 3], gecko, &mut rng_g)
            .expect("gecko hit");
        let deathclaw_hit =
            evaluate_impact(HIGHWAYMAN_MASS, [0.0, 6.0, 0.0], [0.0; 3], deathclaw, &mut rng_d)
                .expect("deathclaw hit");
        assert!(
            gecko_hit.band > deathclaw_hit.band,
            "gecko band {:?} should exceed deathclaw band {:?}",
            gecko_hit.band,
            deathclaw_hit.band
        );
        assert!(
            gecko_hit.damage > deathclaw_hit.damage * 4.0,
            "gecko damage {:.1} should greatly exceed deathclaw damage {:.1}",
            gecko_hit.damage,
            deathclaw_hit.damage
        );
        assert_eq!(deathclaw_hit.band, ImpactBand::Low);
        assert!(gecko_hit.damage > 60.0, "6 m/s car should kill a gecko");
    }

    #[test]
    fn truck_at_20_mps_picks_gore_more_often_than_car_at_5_mps_seeded() {
        let human = ActorMassClass::Human.mass_kg();
        let trials = 200;
        let mut truck_rng = SplitMix(0x5EED_CAFE);
        let mut car_rng = SplitMix(0x5EED_CAFE);

        let mut truck_gore = 0u32;
        let mut truck_gibs = 0u32;
        let mut car_gore = 0u32;

        for _ in 0..trials {
            let t = evaluate_impact(TRUCK_MASS, [0.0, 20.0, 0.0], [0.0; 3], human, &mut truck_rng)
                .expect("truck hit");
            assert_eq!(t.band, ImpactBand::Top);
            if t.gore != GoreOutcome::None {
                truck_gore += 1;
            }
            if t.gore == GoreOutcome::Gib {
                truck_gibs += 1;
            }

            let c =
                evaluate_impact(HIGHWAYMAN_MASS, [0.0, 5.0, 0.0], [0.0; 3], human, &mut car_rng)
                    .expect("car hit");
            assert_eq!(c.band, ImpactBand::Medium);
            if c.gore != GoreOutcome::None {
                car_gore += 1;
            }
        }

        assert!(
            truck_gore > car_gore,
            "truck @ 20 m/s gore ({truck_gore}) must exceed car @ 5 m/s gore ({car_gore})"
        );
        assert_eq!(car_gore, 0, "car @ 5 m/s should knock down without gore");
        assert!(
            truck_gore > trials / 2,
            "truck @ 20 m/s should trigger gore frequently (got {truck_gore}/{trials})"
        );
        assert!(
            truck_gore < trials,
            "gore is a chance, not certainty (got {truck_gore}/{trials})"
        );
        assert!(
            truck_gibs > 0,
            "truck @ 20 m/s in top band should trigger body-split gibs sometimes"
        );
    }

    #[test]
    fn momentum_exchange_slows_vehicle_without_instant_stop() {
        let human = ActorMassClass::Human.mass_kg();
        let gecko = ActorMassClass::Tiny.mass_kg();
        let deathclaw = ActorMassClass::Massive.mass_kg();

        let truck_resp = compute_momentum_exchange(TRUCK_MASS, [0.0, 20.0, 0.0], [0.0; 3], human);
        assert!(
            truck_resp.new_vel_mps[1] < 20.0,
            "truck must slow down on impact, got {}",
            truck_resp.new_vel_mps[1]
        );
        assert!(
            truck_resp.new_vel_mps[1] > 18.5,
            "truck hitting human must not instant-stop, got {}",
            truck_resp.new_vel_mps[1]
        );

        let bike_resp = compute_momentum_exchange(BIKE_MASS_KG, [0.0, 10.0, 0.0], [0.0; 3], human);
        assert!(bike_resp.new_vel_mps[1] < 10.0);
        assert!(bike_resp.new_vel_mps[1] > 6.0);
        assert!(
            bike_resp.speed_retention < truck_resp.speed_retention,
            "lighter bike loses a bigger share of speed than a heavy truck"
        );

        let vs_gecko = compute_momentum_exchange(HIGHWAYMAN_MASS, [0.0, 15.0, 0.0], [0.0; 3], gecko);
        let vs_dc =
            compute_momentum_exchange(HIGHWAYMAN_MASS, [0.0, 15.0, 0.0], [0.0; 3], deathclaw);
        assert!(
            vs_dc.new_vel_mps[1] < vs_gecko.new_vel_mps[1],
            "deathclaw must slow the car more than a gecko"
        );
    }

    #[test]
    fn creature_mass_classification_separates_gecko_human_and_deathclaw() {
        assert_eq!(
            ActorMassClass::classify(true, Some("CrGecko"), Some("Gecko"), 1.0),
            ActorMassClass::Tiny
        );
        assert_eq!(
            ActorMassClass::classify(false, Some("GSChet"), Some("Chet"), 1.0),
            ActorMassClass::Human
        );
        assert_eq!(
            ActorMassClass::classify(true, Some("CrSuperMutant"), Some("Super Mutant"), 1.0),
            ActorMassClass::Heavy
        );
        assert_eq!(
            ActorMassClass::classify(true, Some("CrDeathclaw"), Some("Deathclaw"), 1.0),
            ActorMassClass::Massive
        );
    }

    #[test]
    fn gore_part_selection_uses_torso_explode_for_gib_and_limb_for_limb() {
        let humanoid = [
            BodyPartDesc { index: 0, location: 0, severable: false, explodable: true },
            BodyPartDesc { index: 1, location: 1, severable: true, explodable: true },
            BodyPartDesc { index: 2, location: 3, severable: true, explodable: false },
        ];
        assert_eq!(select_gore_part(&humanoid, GoreOutcome::Gib, 0.2), Some((0, Fate::Explode)));
        assert_eq!(select_gore_part(&humanoid, GoreOutcome::Limb, 0.0), Some((1, Fate::Sever)));
        assert_eq!(select_gore_part(&humanoid, GoreOutcome::Limb, 0.9), Some((2, Fate::Sever)));
        assert_eq!(select_gore_part(&humanoid, GoreOutcome::None, 0.5), None);
    }

    #[test]
    fn hit_log_matches_expected_format() {
        let line = format_hit_log("Truck", 0x0010_4E87, 20.0, 380_000.0, ImpactBand::Top, GoreOutcome::Gib);
        assert_eq!(
            line,
            "mod vehicle hit: Truck -> 00104E87 speed=20.00 E=380000 band=top gore=gib"
        );
    }
}
