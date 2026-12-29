//! Vehicle-vs-actor impact resolution (cars, trucks, and the kinematic motorcycle).
//!
//! [hypothesis] Closing speed along the actor-to-chassis normal determines the
//! impulse and energy. See docs/spec-notes/vehicle-actor-hits.md.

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
/// How long a struck actor and the vehicle have to be apart before they can strike again [design].
const CONTACT_BREAK_SECS: f64 = 0.75;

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
    /// `< ~3 m/s` or low effective energy: horizontal shove only.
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
    /// Closing speed along the contact normal in m/s.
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
pub fn roll_gore(
    band: ImpactBand,
    effective_energy_j: f32,
    r_gore: f32,
    r_gib: f32,
) -> GoreOutcome {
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
    let normal = -Vec3::from_array(vehicle_vel_mps).try_normalize()?;
    evaluate_contact(
        vehicle_mass_kg,
        vehicle_vel_mps,
        actor_vel_mps,
        target_mass_kg,
        normal,
        false,
        rng,
    )
}

fn evaluate_contact(
    vehicle_mass_kg: f32,
    vehicle_vel_mps: [f32; 3],
    actor_vel_mps: [f32; 3],
    target_mass_kg: f32,
    normal: Vec3,
    dismember: bool,
    rng: &mut SplitMix,
) -> Option<ImpactOutcome> {
    let vehicle = Vec3::from_array(vehicle_vel_mps);
    let rel_speed_mps = (Vec3::from_array(actor_vel_mps) - vehicle).dot(normal);
    if !rel_speed_mps.is_finite()
        || rel_speed_mps < MIN_IMPACT_SPEED_MPS
        || -vehicle.dot(normal) < MIN_IMPACT_SPEED_MPS
    {
        return None;
    }
    let energy_j = impact_energy_j(vehicle_mass_kg, rel_speed_mps);
    let m_t = target_mass_kg.max(10.0);
    let effective_energy_j = energy_j * (HUMAN_MASS_KG / m_t);
    let band = if -vehicle.dot(normal) < LOW_BAND_SPEED_MPS {
        ImpactBand::Low
    } else {
        select_band(vehicle_mass_kg, rel_speed_mps, m_t)
    };

    let damage = match band {
        ImpactBand::Low => 0.0,
        ImpactBand::Medium => {
            let t = ((effective_energy_j - MEDIUM_BAND_ENERGY_J).max(0.0)
                / (HIGH_BAND_ENERGY_J - MEDIUM_BAND_ENERGY_J))
                .clamp(0.0, 1.0);
            // A walking-pace hit injures; the full curve starts at the High band's speed.
            let pace = ((rel_speed_mps - LOW_BAND_SPEED_MPS)
                / (HIGH_BAND_MIN_SPEED_MPS - LOW_BAND_SPEED_MPS))
                .clamp(0.0, 1.0);
            (15.0 + 135.0 * t.sqrt()) * (0.2 + 0.8 * pace)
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

    let dir_xy = Vec3::from_array(vehicle_vel_mps)
        .truncate()
        .normalize_or_zero();

    // Lighter targets fly farther; massive targets resist launch.
    let mass_throw_scale = (HUMAN_MASS_KG / m_t).sqrt().clamp(0.35, 1.5);
    let (shove_speed_u, launch_vel_u) = match band {
        ImpactBand::Low => {
            let shove =
                (rel_speed_mps * UNITS_PER_METRE * 0.65 * mass_throw_scale).clamp(60.0, 220.0);
            let gentle = (-normal.with_z(0.0).normalize_or_zero() * shove).to_array();
            (shove, gentle)
        }
        ImpactBand::Medium => {
            let horiz =
                (rel_speed_mps * UNITS_PER_METRE * 0.95 * mass_throw_scale).clamp(220.0, 950.0);
            let up = (horiz * 0.35).clamp(110.0, 360.0);
            (horiz, [dir_xy[0] * horiz, dir_xy[1] * horiz, up])
        }
        ImpactBand::High => {
            let horiz =
                (rel_speed_mps * UNITS_PER_METRE * 1.15 * mass_throw_scale).clamp(520.0, 1500.0);
            let up = (horiz * 0.40).clamp(200.0, 520.0);
            (horiz, [dir_xy[0] * horiz, dir_xy[1] * horiz, up])
        }
        ImpactBand::Top => {
            let horiz =
                (rel_speed_mps * UNITS_PER_METRE * 1.25 * mass_throw_scale).clamp(700.0, 1900.0);
            let up = (horiz * 0.45).clamp(260.0, 640.0);
            (horiz, [dir_xy[0] * horiz, dir_xy[1] * horiz, up])
        }
    };

    let (gore_chance, gib_share, gore) = if dismember {
        let (chance, share) = gore_probabilities(band, effective_energy_j);
        (
            chance,
            share,
            roll_gore(band, effective_energy_j, rng.next_f32(), rng.next_f32()),
        )
    } else {
        (0.0, 0.0, GoreOutcome::None)
    };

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
    let v_before =
        (vehicle_vel_mps[0].powi(2) + vehicle_vel_mps[1].powi(2) + vehicle_vel_mps[2].powi(2))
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
    /// A host-simulated bike and this driver's mount generation.
    RemoteBike(Entity, u32),
}

impl VehicleHitSource {
    // Contact belongs to the chassis. Generation zero is never a live reservation.
    fn contact_source(self, local_root: Option<Entity>) -> Self {
        match self {
            Self::RemoteBike(root, _) => Self::RemoteBike(root, 0),
            Self::Motorcycle => local_root.map_or(self, |root| Self::RemoteBike(root, 0)),
            Self::PhysVehicle(_) => self,
        }
    }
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

/// The last counted contact of one vehicle and actor.
struct Contact {
    last: f64,
    /// The hit was hard enough to hurt, not only shove.
    hurt: bool,
}

impl Contact {
    fn live(&self, now: f64) -> bool {
        let held = if self.hurt {
            CONTACT_BREAK_SECS
        } else {
            HIT_COOLDOWN_SECS
        };
        now - self.last < held
    }
}

/// Persistent RNG and per-pair hit cooldowns for vehicle-vs-actor impacts.
#[derive(Resource)]
pub struct VehicleHitState {
    rng: SplitMix,
    cooldowns: HashMap<(VehicleHitSource, u32), Contact>,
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

impl VehicleHitState {
    /// Whether this contact belongs to a hit already counted. An actor who was hurt and stays
    /// against the vehicle (carried on the hood) is in that same hit until the two come apart.
    fn already_struck(&mut self, key: (VehicleHitSource, u32), now: f64) -> bool {
        match self.cooldowns.get_mut(&key) {
            Some(contact) if contact.live(now) => {
                if contact.hurt {
                    contact.last = now;
                }
                true
            }
            _ => false,
        }
    }

    fn record_strike(&mut self, key: (VehicleHitSource, u32), now: f64, hurt: bool) {
        self.cooldowns.insert(key, Contact { last: now, hurt });
    }
}

type VehicleSources<'w> = (
    Option<ResMut<'w, crate::coop_tables::Tables>>,
    Option<ResMut<'w, crate::coop_vehicles::CoopVehicles>>,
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
    Option<ResMut<'w, crate::phys::StagedPhys>>,
    ResMut<'w, SimState>,
    Option<ResMut<'w, ScriptState>>,
);

type HitMessages<'w> = (
    MessageWriter<'w, ActorHit>,
    MessageWriter<'w, ActorPush>,
    MessageWriter<'w, Knockback>,
    MessageWriter<'w, ForcedHitReaction>,
);

const BIKE_THROW_ENERGY_J: f32 = 25_000.0;

fn contact_allowed(
    guest: bool,
    driver: Option<FormId>,
    target: FormId,
    allies: bool,
    friendly_fire: bool,
) -> bool {
    !guest && driver != Some(target) && (!allies || friendly_fire)
}

fn road_blast_blocked(
    game: &fnv_game::Game<'_>,
    off: bool,
    by: Option<FormId>,
    target: FormId,
) -> bool {
    (off || game.coop_no_friendly_fire)
        && by.map_or_else(
            || game.is_coop_player(target) || game.is_coop_companion(target),
            |_| game.coop_friendly_hit(by, target),
        )
}

pub(crate) fn lethal_damage(
    game: &mut fnv_game::Game<'_>,
    by: Option<FormId>,
    target: FormId,
    damage: f32,
) -> f32 {
    let mult = game.damage_mult(by, target);
    if mult <= 0.0 {
        return damage;
    }
    let (now, _) = game.health_now_and_full(target);
    damage.max(((now + 1.0) / mult) as f32)
}

fn impact_info(hit: &PendingVehicleHit, dir: [f32; 3], damage: f32) -> HitInfo {
    HitInfo {
        attacker: hit.attacker,
        location: 0,
        base_weapon_damage: f64::from(damage),
        hit_pos: Some(hit.point),
        hit_dir: Some(dir),
        ..HitInfo::default()
    }
}

/// Resolve vehicle-vs-actor impacts from both Phase 2D dynamic vehicles and the motorcycle.
///
/// Runs inside [`crate::combat::CombatSteps`] right before [`crate::dismember::resolve`]
/// so any gore / dismemberment checks queued here resolve in the same frame.
pub(crate) fn apply_vehicle_hits(
    (time, combat, mut state, mut queue): HitBookkeeping,
    (mut phys, mut staged, mut sim, mut script): HitWorld,
    (mut tables, mut shared, p2d, p2c, mut ride): VehicleSources,
    (mut stats, mut feedback, mut hud, parts, mut dm): HitCombatIo,
    (mut actor_hits, mut actor_pushes, mut knockbacks, mut forced): HitMessages,
) {
    state.elapsed += f64::from(time.delta_secs().clamp(0.0, 0.25));
    let now = state.elapsed;
    state.cooldowns.retain(|_, contact| contact.live(now));

    let mut pending = std::mem::take(&mut queue.pending);

    // Pull dynamic Phase 2D vehicle-actor hits from PhysWorld.
    let mut offscreen = Vec::new();
    if let Some(main) = phys.as_deref_mut() {
        let main_id = main.instance;
        let mut collect = |p: &mut PhysState| {
            for raw in p.world.drain_vehicle_actor_hits() {
                let origin = p2d.as_deref().and_then(|b| b.body_owner(raw.vehicle_id));
                if origin.is_some_and(|(_, id)| id != p.instance)
                    || (p.instance != main_id && origin.is_none()) { continue; }
                let actor_id = p2c
                    .as_deref()
                    .map(|b| b.resolve_bridge_ref(raw.actor_id))
                    .unwrap_or(raw.actor_id);
                if p2d.as_deref().is_some_and(|b| b.is_actor_seated(actor_id)) { continue; }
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
                let contact = PendingVehicleHit {
                    source: VehicleHitSource::PhysVehicle(raw.vehicle_id),
                    vehicle_label,
                    vehicle_mass_kg: mass_kg,
                    vehicle_vel_mps: raw.vehicle_vel_mps,
                    actor_id,
                    attacker: driver.map(FormId),
                    point: raw.point,
                    normal: raw.normal,
                };
                if p.instance == main_id {
                    pending.push(contact);
                } else {
                    offscreen.push((origin, contact));
                }
            }
        };
        collect(main);
        for p in main.other_worlds(staged.as_deref_mut()) { collect(p); }
    }

    let session = tables.as_deref().filter(|t| t.on);
    let guest = session.is_some_and(|t| !t.host)
        || script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| rt.game.coop_guest);
    let motions = shared
        .as_deref_mut()
        .map(|s| std::mem::take(&mut s.motions))
        .unwrap_or_default();
    // Both peers use the same presentation and stagger fallback. This closure
    // cannot inflict damage or send another hit.
    let mut react = |script: Option<&mut ScriptState>,
                     sim: &mut SimState,
                     actor: u32,
                     by: Option<FormId>,
                     point: [f32; 3],
                     dv: [f32; 3],
                     fallen: bool| {
        if fallen {
            if dv[2] > 0.0 {
                actor_pushes.write(ActorPush {
                    form_id: actor,
                    point,
                    dv,
                });
            }
            return;
        }
        let knockdown = dv[2] > 0.0;
        if knockdown {
            let knocked = script.and_then(|s| s.rt.as_mut()).is_some_and(|rt| {
                with_world(rt, sim, |rt| rt.game.knock_down(FormId(actor), by, dv))
            });
            if knocked {
                return;
            }
            forced.write(ForcedHitReaction {
                form_id: actor,
                location: 0,
                by: "vehicle impact",
            });
        }
        let duration = if knockdown { 0.45 } else { 0.35 };
        if let Some(kb) = Knockback::of(actor, dv, dv[0].hypot(dv[1]), duration) {
            knockbacks.write(kb);
        }
    };
    if guest {
        // Local contacts were drained above. Only the host's impulse is replayed,
        // never its damage, crime, vehicle response or mod event.
        for msg in motions {
            let crate::coop_vehicles::Msg::ActorMotion {
                actor,
                point,
                dv,
                fallen,
            } = msg
            else {
                continue;
            };
            react(
                script.as_deref_mut(),
                &mut sim,
                actor,
                None,
                point,
                dv,
                fallen,
            );
        }
        return;
    }

    // A marker placed at PLAYER_REF would detonate in the host's street.
    // Consume the captured victims once, even if the last car has since parked.
    if let Some(b) = p2d.as_deref() {
        for blast in b.take_detonations() {
            if !session.is_some_and(|t| t.host) {
                continue;
            }
            let Some(p) = phys
                .as_deref_mut()
                .and_then(|main| main.owner_mut(staged.as_deref_mut(), blast.owner))
            else {
                continue;
            };
            let by = blast.attacker.map(FormId);
            let form = FormId(blast.form);
            let hits = crate::combat::road_blast_hits(
                &combat,
                p,
                script.as_deref(),
                &sim,
                form,
                blast.point,
                &blast.victims,
            );
            for hit in hits {
                let id = hit.actor as u32;
                let target = FormId(id);
                let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else { continue };
                let game = &rt.game;
                let remote = game.is_coop_actor(target);
                if (!remote && !sim.is_actor(id)) || game.is_dead(target) {
                    continue;
                }
                if road_blast_blocked(game, stats.coop_friendly_fire_off, by, target) {
                    continue;
                }
                // A stand-in relays the hit. Its own game applies armour once.
                let dealt = if remote {
                    hit.damage
                } else {
                    crate::combat::road_blast_damage(
                        &combat,
                        script.as_deref_mut(),
                        &mut sim,
                        by,
                        target,
                        hit.damage,
                    )
                };
                let info = HitInfo {
                    attacker: by,
                    location: -1,
                    explosion: true,
                    blast: Some(form),
                    hit_pos: Some(blast.victims[&id]),
                    hit_dir: Some(hit.push),
                    base_weapon_damage: f64::from(hit.damage),
                    ..default()
                };
                let _ = apply_hit(
                    script.as_deref_mut(),
                    &mut sim,
                    target,
                    dealt,
                    info,
                    &mut stats,
                    &mut feedback,
                    None,
                    &mut actor_hits,
                    &[],
                    false,
                    None,
                );
            }
            info!("vehicle fire: one detonation in {:08X} at {:?}", blast.world, blast.point);
        }
    }
    // Off unless a code mod asks for it (`vehicle-impacts`). A player is revived whole.
    let dismember = p2d.as_deref().is_some_and(|b| b.hit_dismember());
    for (origin, hit) in pending.into_iter().map(|hit| (None, hit)).chain(offscreen) {
        let mut source = phys.as_deref_mut();
        if let Some((token, id)) = origin {
            let VehicleHitSource::PhysVehicle(pid) = hit.source else { continue };
            if p2d.as_deref().and_then(|b| b.body_owner(pid)) != Some((token, id)) { continue; }
            source = source.and_then(|p| p.owner_mut(staged.as_deref_mut(), id));
            if source.is_none() || hit.actor_id == FormId::PLAYER_REF.0 { continue; }
        }
        let target = FormId(hit.actor_id);
        let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else {
            continue;
        };
        let game = &rt.game;
        let remote = game.is_coop_actor(target);
        let party = |id| id == FormId::PLAYER_REF || game.is_coop_actor(id) || game.is_teammate(id);
        let friendly_fire = !stats.coop_friendly_fire_off
            && (tables.as_deref().is_some_and(|t| t.on) || !game.coop_actors.is_empty());
        if !contact_allowed(
            guest,
            hit.attacker,
            target,
            hit.attacker.is_some_and(party) && party(target),
            friendly_fire,
        ) || (!remote && target != FormId::PLAYER_REF && !sim.is_actor(hit.actor_id))
        {
            continue;
        }

        // Deduplicate rapid multi-frame overlaps against the same actor.
        let local_root = if hit.source == VehicleHitSource::Motorcycle && tables.as_deref().is_some_and(|t| t.on) {
            ride.as_deref().and_then(crate::codemod_ride::RideToggle::mounted_root)
        } else {
            None
        };
        let key = (hit.source.contact_source(local_root), hit.actor_id);
        if state.already_struck(key, now) {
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

        let actor_vel_mps = source
            .as_deref()
            .and_then(|p| p2d.as_deref().and_then(|b| b.road_velocity(p.instance, hit.actor_id))
                .or_else(|| p.codemod_get_velocity(hit.actor_id)))
            .unwrap_or_default()
            .map(|v| v / UNITS_PER_METRE);
        let Some(normal) = Vec3::from_array(hit.normal).try_normalize() else {
            continue;
        };
        let Some(mut outcome) = evaluate_contact(
            hit.vehicle_mass_kg,
            hit.vehicle_vel_mps,
            actor_vel_mps,
            target_mass_kg,
            normal,
            dismember && !remote && target != FormId::PLAYER_REF,
            &mut state.rng,
        ) else {
            continue;
        };

        state.record_strike(key, now, outcome.damage > 0.0);

        // Apply momentum exchange + small jolt back to the striking vehicle.
        // Exchange only normal momentum. Preserve tangential velocity.
        let projected_actor =
            Vec3::from_array(hit.vehicle_vel_mps) + normal * outcome.rel_speed_mps;
        let response = compute_momentum_exchange(
            hit.vehicle_mass_kg,
            hit.vehicle_vel_mps,
            projected_actor.to_array(),
            target_mass_kg,
        );
        match hit.source {
            VehicleHitSource::PhysVehicle(vid) => {
                if let Some(p) = source {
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
            VehicleHitSource::RemoteBike(root, generation) => {
                if let Some(r) = ride.as_deref_mut() {
                    r.remote_hit_response(root, generation, response.speed_retention, response.jolt_intensity);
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

        let rider = match hit.source {
            VehicleHitSource::Motorcycle => Some(FormId::PLAYER_REF),
            VehicleHitSource::RemoteBike(_, generation) => hit
                .attacker
                .filter(|id| feedback.remote_bike_drivers.get(&id.0) == Some(&generation)),
            VehicleHitSource::PhysVehicle(_) => None,
        };
        if let Some(rider) = rider.filter(|_| {
            outcome.effective_energy_j >= BIKE_THROW_ENERGY_J && outcome.band >= ImpactBand::Medium
        }) {
            crate::combat::queue_driver_knock(
                &mut feedback,
                rider,
                crate::codemod_ride::RideKnock {
                    kind: crate::codemod_ride::KnockKind::Collision,
                    dir: hit_dir,
                    force: outcome.rel_speed_mps,
                    heavy: true,
                    knockdown: true,
                    power_attack: false,
                    blast: None,
                },
            );
        }
        let was_dead = game.is_dead(target);
        let lethal = outcome.band >= ImpactBand::High;
        if lethal && !remote {
            if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                outcome.damage = with_world(rt, &mut sim, |rt| {
                    lethal_damage(&mut rt.game, hit.attacker, target, outcome.damage)
                });
            }
        }
        let mut info = impact_info(&hit, hit_dir, outcome.damage);
        if remote && lethal {
            info.location = crate::combat::LETHAL_VEHICLE_LOCATION;
        }
        let hit_res = (outcome.damage > 0.0)
            .then(|| {
                apply_hit(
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
                    false,
                    None,
                )
            })
            .flatten();

        let died_now = hit_res.as_ref().is_some_and(|r| r.died);
        let is_corpse = was_dead || died_now || hit_res.as_ref().is_some_and(|r| r.corpse);

        let dv = outcome.launch_vel_u;
        if let Some(t) = tables.as_deref_mut().filter(|t| t.on && t.host) {
            crate::coop_vehicles::send_motion(t, hit.actor_id, hit.point, dv, is_corpse);
        }
        if !remote {
            react(
                script.as_deref_mut(),
                &mut sim,
                hit.actor_id,
                hit.attacker,
                hit.point,
                dv,
                is_corpse,
            );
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
                    if let Some((part_idx, fate)) =
                        select_gore_part(&descs, outcome.gore, pick_roll)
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
                            dressing: false,
                        });
                        applied_gore = outcome.gore;
                    }
                }
            }
        }

        let owner = match hit.source {
            VehicleHitSource::PhysVehicle(id) => p2d.as_deref().and_then(|b| b.impact_owner(id)),
            VehicleHitSource::Motorcycle | VehicleHitSource::RemoteBike(..) => None,
        };
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            let (owner_mod_id, vehicle) = owner.map_or((None, 0), |(id, token)| (Some(id), token));
            crate::codemods::dispatch_event_v02(
                rt,
                &mut sim,
                fnv_codemod::phase2b::EventV02::VehicleActorHit {
                    owner_mod_id,
                    vehicle,
                    actor: hit.actor_id,
                    point: hit.point,
                    speed: outcome.rel_speed_mps,
                    energy: outcome.energy_j,
                    damage: hit_res.as_ref().map_or(0.0, |r| r.dealt as f32),
                    outcome: if is_corpse || (remote && lethal) {
                        "lethal"
                    } else if outcome.band == ImpactBand::Low {
                        "shove"
                    } else {
                        "knockdown"
                    }
                    .into(),
                },
            );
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
    fn closing_speed_ignores_tangents_and_separation() {
        let mut rng = SplitMix(4);
        let mut contact = |v, a| evaluate_contact(1600.0, v, a, 80.0, Vec3::NEG_Y, false, &mut rng);
        assert!(contact([20.0, 0.0, 0.0], [0.0; 3]).is_none());
        assert!(contact([0.0; 3], [0.0, -6.0, 0.0]).is_none());
        assert!(contact([0.0, 8.0, 0.0], [0.0, 9.0, 0.0]).is_none());
        let slow = contact([20.0, 2.9, 0.0], [0.0, -5.0, 0.0]).unwrap();
        assert_eq!(slow.damage, 0.0);
        assert_eq!(slow.launch_vel_u[2], 0.0);
        let hit = contact([12.0, 8.0, 0.0], [0.0, 5.0, 0.0]).unwrap();
        assert_eq!(hit.rel_speed_mps, 3.0);
        assert_eq!(hit.band, ImpactBand::Medium);
        assert!(hit.launch_vel_u[0] > hit.launch_vel_u[1] && hit.launch_vel_u[2] > 0.0);
        assert_eq!(select_band(1600.0, 15.0, 80.0), ImpactBand::High);
    }

    #[test]
    fn crime_hit_credits_the_driver_and_never_invents_one() {
        for attacker in [Some(FormId::PLAYER_REF), Some(FormId(61)), None] {
            let hit = PendingVehicleHit {
                source: VehicleHitSource::PhysVehicle(5),
                vehicle_label: String::new(),
                vehicle_mass_kg: TRUCK_MASS,
                vehicle_vel_mps: [0.0, 9.0, 0.0],
                actor_id: 42,
                attacker,
                point: [1.0; 3],
                normal: [0.0, -1.0, 0.0],
            };
            let info = impact_info(&hit, [0.0, 1.0, 0.0], 40.0);
            assert_eq!(info.attacker, attacker);
            assert_eq!(info.base_weapon_damage, 40.0);
        }
    }

    #[test]
    fn only_host_can_apply_damage_and_friendly_fire_never_includes_driver() {
        let driver = Some(FormId::PLAYER_REF);
        let target = FormId(42);
        assert!(!contact_allowed(false, driver, target, true, false));
        assert!(contact_allowed(false, driver, target, true, true));
        assert!(!contact_allowed(
            false,
            driver,
            FormId::PLAYER_REF,
            true,
            true
        ));
        let applications = [false, true]
            .into_iter()
            .filter(|&guest| contact_allowed(guest, driver, target, false, false))
            .count();
        assert_eq!(applications, 1);
    }

    #[test]
    fn road_blast_respects_friendly_fire_even_when_the_driver_is_gone() {
        let mut script = ScriptState::over_no_plugins();
        let g = &mut script.rt.as_mut().unwrap().game;
        let guest = FormId(42);
        g.coop_actors.insert(guest, "guest".into());
        g.coop_no_friendly_fire = false;
        assert!(road_blast_blocked(g, true, Some(FormId::PLAYER_REF), guest));
        assert!(road_blast_blocked(g, true, None, guest));
        assert!(!road_blast_blocked(
            g,
            false,
            Some(FormId::PLAYER_REF),
            guest
        ));
        assert!(!road_blast_blocked(g, true, Some(FormId(77)), guest));
        g.coop_no_friendly_fire = true;
        assert!(road_blast_blocked(
            g,
            false,
            Some(FormId::PLAYER_REF),
            guest
        ));
    }

    #[test]
    fn remote_player_damage_is_relayed_once_by_host_only() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        let mut script = ScriptState::over_no_plugins();
        script
            .rt
            .as_mut()
            .unwrap()
            .game
            .coop_actors
            .insert(FormId(42), "guest".into());
        app.insert_resource(script)
            .insert_resource(crate::codemods::m3b_tests::sim())
            .insert_resource(Combat::from_forms(Default::default()))
            .init_resource::<Time>()
            .init_resource::<VehicleHitState>()
            .init_resource::<VehicleHitQueue>()
            .init_resource::<CombatStats>()
            .init_resource::<HitFeedback>()
            .add_message::<ActorHit>()
            .add_message::<ActorPush>()
            .add_message::<Knockback>()
            .add_message::<ForcedHitReaction>();
        let world = app.world_mut();
        let hit = PendingVehicleHit {
            source: VehicleHitSource::PhysVehicle(7),
            vehicle_label: "car".into(),
            vehicle_mass_kg: HIGHWAYMAN_MASS,
            vehicle_vel_mps: [0.0, 8.0, 0.0],
            actor_id: 42,
            attacker: Some(FormId::PLAYER_REF),
            point: [1.0; 3],
            normal: [0.0, -1.0, 0.0],
        };
        for (guest, off, count) in [(true, false, 0), (false, true, 0), (false, false, 1)] {
            world
                .resource_mut::<ScriptState>()
                .rt
                .as_mut()
                .unwrap()
                .game
                .coop_guest = guest;
            world.resource_mut::<CombatStats>().coop_friendly_fire_off = off;
            world
                .resource_mut::<VehicleHitQueue>()
                .pending
                .extend([hit.clone(), hit.clone()]);
            world.run_system_once(apply_vehicle_hits).unwrap();
            assert!(world.resource::<VehicleHitQueue>().pending.is_empty());
            assert_eq!(world.resource::<CombatStats>().coop_hits.len(), count);
        }
        let (by, relayed) = world.resource::<CombatStats>().coop_hits[0];
        assert_eq!(by, hit.attacker);
        assert_eq!(relayed.target, FormId(42));
        assert!(relayed.dealt > 0.0);
    }

    #[test]
    fn a_driver_change_does_not_start_a_second_bike_contact() {
        let root = Entity::PLACEHOLDER;
        let mut state = VehicleHitState::default();
        let first = VehicleHitSource::RemoteBike(root, 10);
        let next = VehicleHitSource::RemoteBike(root, 11);
        state.record_strike((first.contact_source(None), 42), 0.0, true);
        assert!(state.already_struck((next.contact_source(None), 42), 0.1));
        assert!(state.already_struck((VehicleHitSource::Motorcycle.contact_source(Some(root)), 42), 0.2));
        assert!(!state.already_struck((first.contact_source(None), 43), 0.2));
        assert!(!state.already_struck((first.contact_source(None), 42), 1.0));
    }

    #[test]
    fn a_body_carried_on_the_hood_is_struck_once() {
        let mut state = VehicleHitState::default();
        let key = (VehicleHitSource::PhysVehicle(1), 7);
        state.record_strike(key, 0.0, true);
        for step in 1..=25 {
            assert!(state.already_struck(key, f64::from(step) * 0.1));
        }
        assert!(!state.already_struck(key, 2.5 + CONTACT_BREAK_SECS));

        // A shove that hurts nobody does not latch, so driving on into them still hits.
        state.record_strike(key, 10.0, false);
        assert!(state.already_struck(key, 10.3));
        assert!(!state.already_struck(key, 10.01 + HIT_COOLDOWN_SECS));
    }

    #[test]
    fn a_slow_car_injures_a_person_and_a_fast_one_still_kills() {
        let human = ActorMassClass::Human.mass_kg();
        let damage = |speed: f32| {
            evaluate_impact(
                HIGHWAYMAN_MASS,
                [0.0, speed, 0.0],
                [0.0; 3],
                human,
                &mut SplitMix(1),
            )
            .expect("hit")
            .damage
        };
        assert!(
            (10.0..30.0).contains(&damage(4.6)),
            "10 mph: {}",
            damage(4.6)
        );
        assert!(damage(9.0) > 90.0, "20 mph: {}", damage(9.0));
        assert!(damage(15.5) >= 150.0, "35 mph: {}", damage(15.5));
    }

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
        let gecko_hit = evaluate_impact(
            HIGHWAYMAN_MASS,
            [0.0, 6.0, 0.0],
            [0.0; 3],
            gecko,
            &mut rng_g,
        )
        .expect("gecko hit");
        let deathclaw_hit = evaluate_impact(
            HIGHWAYMAN_MASS,
            [0.0, 6.0, 0.0],
            [0.0; 3],
            deathclaw,
            &mut rng_d,
        )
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
    fn dismemberment_hook_defaults_off() {
        let mut rng = SplitMix(1);
        let hit = evaluate_impact(TRUCK_MASS, [0.0, 25.0, 0.0], [0.0; 3], 80.0, &mut rng).unwrap();
        assert_eq!(hit.gore, GoreOutcome::None);
        assert_eq!(hit.gore_chance, 0.0);
        assert_eq!(
            roll_gore(hit.band, hit.effective_energy_j, 0.0, 0.0),
            GoreOutcome::Gib
        );
    }

    #[test]
    fn limbs_go_by_speed_and_mass_once_a_mod_turns_it_on() {
        let hits = |mass, speed, on| {
            let mut rng = SplitMix(7);
            (0..400)
                .filter_map(|_| {
                    evaluate_contact(
                        mass,
                        [0.0, speed, 0.0],
                        [0.0; 3],
                        80.0,
                        Vec3::NEG_Y,
                        on,
                        &mut rng,
                    )
                })
                .filter(|hit| hit.gore != GoreOutcome::None)
                .count()
        };
        assert_eq!(hits(TRUCK_MASS, 25.0, false), 0);
        assert_eq!(
            hits(TRUCK_MASS, 5.0, true),
            0,
            "a slow hit leaves a whole body"
        );
        let (car, truck) = (
            hits(HIGHWAYMAN_MASS, 15.5, true),
            hits(TRUCK_MASS, 25.0, true),
        );
        assert!(car < truck && truck > 0 && truck < 400, "{car} {truck}");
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

        let vs_gecko =
            compute_momentum_exchange(HIGHWAYMAN_MASS, [0.0, 15.0, 0.0], [0.0; 3], gecko);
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
            BodyPartDesc {
                index: 0,
                location: 0,
                severable: false,
                explodable: true,
            },
            BodyPartDesc {
                index: 1,
                location: 1,
                severable: true,
                explodable: true,
            },
            BodyPartDesc {
                index: 2,
                location: 3,
                severable: true,
                explodable: false,
            },
        ];
        assert_eq!(
            select_gore_part(&humanoid, GoreOutcome::Gib, 0.2),
            Some((0, Fate::Explode))
        );
        assert_eq!(
            select_gore_part(&humanoid, GoreOutcome::Limb, 0.0),
            Some((1, Fate::Sever))
        );
        assert_eq!(
            select_gore_part(&humanoid, GoreOutcome::Limb, 0.9),
            Some((2, Fate::Sever))
        );
        assert_eq!(select_gore_part(&humanoid, GoreOutcome::None, 0.5), None);
    }

    #[test]
    fn hit_log_matches_expected_format() {
        let line = format_hit_log(
            "Truck",
            0x0010_4E87,
            20.0,
            380_000.0,
            ImpactBand::Top,
            GoreOutcome::Gib,
        );
        assert_eq!(
            line,
            "mod vehicle hit: Truck -> 00104E87 speed=20.00 E=380000 band=top gore=gib"
        );
    }
}
