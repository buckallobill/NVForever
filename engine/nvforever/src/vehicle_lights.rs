//! Working, co-op synced lights for mod vehicles (`truck.glb`, `highwayman.glb`,
//! and the motorcycle `moto.glb`).
//!
//! Reuses the Pip-Boy flashlight's light construction (`crate::flashlight`),
//! toggle input (`nvf_play::flashlight::VehicleLightToggle`), and co-op
//! `PlayerState` sync channel (`nvf_coop::net::VehicleLightSync`) so every
//! client and late joiner sees host-authoritative headlights, tail/brake
//! lights, reverse lights, and glowing lens meshes.

use bevy::ecs::system::SystemParam;
use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_coop::net::{vehicle_light_mask, VehicleLightSync, MAX_VEHICLE_LIGHTS};
use nvf_play::codemod_p2d::Phase2dBridge;
use nvf_play::codemod_ride::{RideMesh, RideToggle};
use nvf_play::flashlight::VehicleLightToggle;
use nvf_play::vehicle_custom::VehicleHandleToken;
use std::collections::{BTreeMap, BTreeSet};

use crate::codemod_gltf::GltfMaterialName;
use crate::codemod_gltf_pbr::CodemodPbrMaterial;
use crate::codemod_vehicles::CodemodVehiclesRenderState;
use crate::flashlight::{
    vehicle_spot_light, BRIGHTNESS, COLOUR_RGB, RANGE, UNITS_PER_METRE,
};

pub use nvf_play::codemod_ride::VehicleAssetName;

/// Identifies which light slot on a vehicle an entity represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VehicleLightSlot {
    HeadLeft,
    HeadRight,
    HeadCenter,
    TailLeft,
    TailRight,
    TailCenter,
    Reverse,
    ReverseRight,
}

/// Marker component on Bevy light entities owned by [`VehicleLightsState`].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleLightEntity {
    pub vehicle_id: u32,
    pub slot: VehicleLightSlot,
}

/// Headlight beam mode cycled by the driver's flashlight key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeadlightMode {
    #[default]
    Off,
    Low,
    High,
}

impl HeadlightMode {
    /// Cycle `Off -> Low -> High -> Off`.
    pub fn toggle(self) -> Self {
        match self {
            HeadlightMode::Off => HeadlightMode::Low,
            HeadlightMode::Low => HeadlightMode::High,
            HeadlightMode::High => HeadlightMode::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            HeadlightMode::Off => "off",
            HeadlightMode::Low => "low",
            HeadlightMode::High => "high",
        }
    }

    fn from_saved(mode: u8) -> Self {
        match mode {
            1 => Self::Low,
            2 => Self::High,
            _ => Self::Off,
        }
    }

    fn saved(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Low => 1,
            Self::High => 2,
        }
    }

    pub fn from_mask(mask: u8) -> Self {
        if mask & vehicle_light_mask::HEAD_HIGH != 0 {
            HeadlightMode::High
        } else if mask & vehicle_light_mask::HEAD_LOW != 0 {
            HeadlightMode::Low
        } else {
            HeadlightMode::Off
        }
    }

    pub fn mask_bits(self) -> u8 {
        match self {
            HeadlightMode::Off => 0,
            HeadlightMode::Low => vehicle_light_mask::HEAD_LOW | vehicle_light_mask::TAIL,
            HeadlightMode::High => vehicle_light_mask::HEAD_HIGH | vehicle_light_mask::TAIL,
        }
    }
}

/// Compute the synced light bitmask from headlight mode and live driver inputs.
///
/// Headlights (and their companion tail lights) persist if left on when nobody
/// drives; brake and reverse lights are only active while a driver is seated.
pub fn compute_vehicle_light_mask(
    headlights: HeadlightMode,
    has_driver: bool,
    braking: bool,
    reversing: bool,
) -> u8 {
    let mut mask = headlights.mask_bits();
    if has_driver {
        if braking {
            mask |= vehicle_light_mask::BRAKE;
        }
        if reversing {
            mask |= vehicle_light_mask::REVERSE;
        }
    }
    mask
}

/// Extract a clean vehicle label from an asset path (e.g. `assets/meshes/truck.glb` -> `truck`).
pub fn vehicle_label_from_asset(asset: &str, fallback: &str) -> String {
    let file = asset.rsplit(['/', '\\']).next().unwrap_or(asset);
    let stem = file
        .strip_suffix(".glb")
        .or_else(|| file.strip_suffix(".GLB"))
        .or_else(|| file.strip_suffix(".gltf"))
        .or_else(|| file.strip_suffix(".GLTF"))
        .unwrap_or(file)
        .trim();
    if !stem.is_empty() {
        stem.to_owned()
    } else if !fallback.trim().is_empty() {
        fallback.trim().to_owned()
    } else {
        "vehicle".to_owned()
    }
}

pub(crate) fn car_id(net: u64) -> u32 {
    vehicle_id_for(&format!("car/{net}"), 0)
}

/// Stable non-zero FNV-1a 32-bit vehicle ID shared identically across host,
/// guests, and late joiners for a `(label, ordinal)` pair.
pub fn vehicle_id_for(label: &str, ordinal: usize) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in label.bytes().map(|c| c.to_ascii_lowercase()) {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    if ordinal > 0 {
        h ^= u32::from(b'#');
        h = h.wrapping_mul(0x0100_0193);
        for b in (ordinal as u32).to_le_bytes() {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// Recognized glTF vehicle lens material roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LensKind {
    Headlight,
    Taillight,
    Brakelight,
    Reverselight,
}

impl LensKind {
    pub fn from_material_name(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("headlight_glass") {
            Some(LensKind::Headlight)
        } else if name.eq_ignore_ascii_case("taillight_glass") {
            Some(LensKind::Taillight)
        } else if name.eq_ignore_ascii_case("brakelight_glass") {
            Some(LensKind::Brakelight)
        } else if name.eq_ignore_ascii_case("reverselight_glass") {
            Some(LensKind::Reverselight)
        } else {
            None
        }
    }
}

/// HDR emissive color applied to a vehicle lens mesh for the current light mask.
pub fn lens_emissive(kind: LensKind, mask: u8) -> LinearRgba {
    match kind {
        LensKind::Headlight => match HeadlightMode::from_mask(mask) {
            HeadlightMode::Off => LinearRgba::BLACK,
            HeadlightMode::Low => LinearRgba::rgb(6.0, 5.4, 4.2),
            HeadlightMode::High => LinearRgba::rgb(14.0, 13.0, 10.5),
        },
        LensKind::Taillight => {
            if mask & vehicle_light_mask::BRAKE != 0 {
                LinearRgba::rgb(3.4, 0.0, 0.0)
            } else if mask & vehicle_light_mask::TAIL != 0 {
                LinearRgba::rgb(0.18, 0.0, 0.0)
            } else {
                LinearRgba::BLACK
            }
        }
        LensKind::Brakelight => {
            if mask & vehicle_light_mask::BRAKE != 0 {
                LinearRgba::rgb(3.4, 0.0, 0.0)
            } else {
                LinearRgba::BLACK
            }
        }
        LensKind::Reverselight => {
            if mask & vehicle_light_mask::REVERSE != 0 {
                LinearRgba::rgb(5.0, 5.0, 5.5)
            } else {
                LinearRgba::BLACK
            }
        }
    }
}

// --- Photometric tuning (reusing flashlight display units & warm incandescent RGB) ---
const HEADLIGHT_COLOUR: [f32; 3] = [
    COLOUR_RGB[0] as f32 / 255.0,
    COLOUR_RGB[1] as f32 / 255.0,
    COLOUR_RGB[2] as f32 / 255.0,
];
const TAIL_COLOUR: [f32; 3] = [1.0, 0.08, 0.04];
const BRAKE_COLOUR: [f32; 3] = [1.0, 0.05, 0.02];
const REVERSE_COLOUR: [f32; 3] = [0.95, 0.96, 1.0];

// The headlamps [design], per lamp: a car has two, a bike one. Cone angles are from the axis. Both beams take
// the flashlight's near ramp ([`crate::lights::display_shader::flashlight_near_factor`]), so the strength goes
// down the road without washing out what stands right at the bumper.
const HEAD_LOW_BRIGHTNESS_CAR: f32 = BRIGHTNESS * 2.4;
const HEAD_HIGH_BRIGHTNESS_CAR: f32 = BRIGHTNESS * 2.6;
const HEAD_LOW_BRIGHTNESS_BIKE: f32 = BRIGHTNESS * 2.25;
const HEAD_HIGH_BRIGHTNESS_BIKE: f32 = BRIGHTNESS * 3.25;
const HEAD_LOW_RANGE: f32 = RANGE * 1.5;
const HEAD_HIGH_RANGE: f32 = RANGE * 2.5;
// A car's low beam is narrower and flatter at the edge than a bike's: at its strength the wider cone put
// more on an oncoming driver close by than the high beam does.
const HEAD_LOW_OUTER_DEG_CAR: f32 = 36.0;
const HEAD_LOW_INNER_DEG_CAR: f32 = 11.0;
const HEAD_LOW_OUTER_DEG_BIKE: f32 = 41.0;
const HEAD_LOW_INNER_DEG_BIKE: f32 = 8.0;
const HEAD_HIGH_OUTER_DEG: f32 = 36.0;
const HEAD_HIGH_INNER_DEG: f32 = 9.0;
const HEAD_LOW_PITCH_RAD_CAR: f32 = -1.5_f32.to_radians();
const HEAD_LOW_PITCH_RAD_BIKE: f32 = -2.5_f32.to_radians();
const HEAD_HIGH_PITCH_RAD: f32 = -0.75_f32.to_radians();

const TAIL_BRIGHTNESS: f32 = 0.25;
const TAIL_RANGE: f32 = 350.0;
const BRAKE_BRIGHTNESS: f32 = 0.85;
const BRAKE_RANGE: f32 = 460.0;
const REVERSE_BRIGHTNESS: f32 = 0.45;
const REVERSE_RANGE: f32 = 520.0;
// Rear lamps throw a wide cone backwards and a little down (a lamp lights what is behind it,
// not the car's own body or the road beside it).
const REAR_INNER_DEG: f32 = 40.0;
const REAR_OUTER_DEG: f32 = 72.0;
const REAR_PITCH_RAD: f32 = -18.0_f32.to_radians();

// --- World-space offsets (metres * UNITS_PER_METRE) ---
const CAR_HEAD_FWD_OFFSET: f32 = 0.16 * UNITS_PER_METRE;
const CAR_TAIL_BACK_OFFSET: f32 = 0.14 * UNITS_PER_METRE;
const CAR_REVERSE_BACK_OFFSET: f32 = 0.18 * UNITS_PER_METRE;

/// Bike headlight offset from `moto.glb`'s `steer` marker: 0.22 m forward along the
/// horizontal fork direction and 0.12 m down (placing the spot at the headlamp nacelle).
pub const BIKE_HEAD_FROM_STEER_FWD_M: f32 = 0.22;
pub const BIKE_HEAD_FROM_STEER_DOWN_M: f32 = 0.12;
/// Bike tail/brake light offset from `moto.glb`'s `wheel_r` marker: 0.24 m behind and
/// 0.44 m above the rear axle (rear fender tail lamp).
pub const BIKE_TAIL_FROM_WHEEL_R_BACK_M: f32 = 0.24;
pub const BIKE_TAIL_FROM_WHEEL_R_UP_M: f32 = 0.44;

#[derive(Clone, Copy, Debug, PartialEq)]
enum LightSpec {
    Spot {
        colour: [f32; 3],
        range: f32,
        brightness: f32,
        inner_deg: f32,
        outer_deg: f32,
        shadows: bool,
        /// Weak right at the lamp and full from 400 units on, as the flashlight is.
        near_ramp: bool,
    },
}

/// Co-op + local state for all mod vehicle lights.
#[derive(Resource, Default)]
pub struct VehicleLightsState {
    local_headlights: BTreeMap<u32, HeadlightMode>,
    local_masks: BTreeMap<u32, u8>,
    active_driver_vehicle: Option<u32>,
    guest_lit_vehicles: BTreeSet<u32>,
    coop_connected: bool,
    coop_is_host: bool,
    host_authoritative: BTreeMap<u32, u8>,
    last_logged: BTreeMap<u32, u8>,
    light_roots: BTreeMap<u32, (Entity, Option<HandleToken>)>,
    spawned_lights: BTreeMap<(u32, VehicleLightSlot), (Entity, LightSpec, bool)>,
    applied_lens_masks: BTreeMap<Entity, u8>,
    head_glass: BTreeMap<Entity, Option<HeadGlass>>,
    lens_mesh: Option<Handle<Mesh>>,
    lens_materials: BTreeMap<u8, Handle<StandardMaterial>>,
}

impl VehicleLightsState {
    /// Update whether this client is offline, co-op host, or co-op guest.
    pub fn set_coop_role<const MODDED: bool>(&mut self, connected: bool, is_host: bool) {
        if MODDED && self.coop_connected && !self.coop_is_host && (!connected || is_host) {
            self.local_headlights.clear();
            self.local_masks.clear();
            self.active_driver_vehicle = None;
        }
        if self.coop_connected && (!connected || (MODDED && is_host != self.coop_is_host)) {
            self.host_authoritative.clear();
            self.guest_lit_vehicles.clear();
        }
        if connected && is_host && (!self.coop_connected || !self.coop_is_host) {
            // Seed host-authoritative lights from any vehicles already lit before hosting.
            for (&vid, &mask) in &self.local_masks {
                if mask != 0 {
                    self.host_authoritative.insert(vid, mask);
                }
            }
        }
        self.coop_connected = connected;
        self.coop_is_host = is_host;
    }

    /// Toggle the headlights on `vehicle_id` (`Off -> Low -> High -> Off`) and return
    /// the new [`HeadlightMode`].
    pub fn toggle_headlights(&mut self, vehicle_id: u32) -> HeadlightMode {
        let next = self
            .local_headlights
            .get(&vehicle_id)
            .copied()
            .unwrap_or_default()
            .toggle();
        self.local_headlights.insert(vehicle_id, next);
        next
    }

    /// Effective light bitmask to render for `vehicle_id`.
    /// In co-op (host or guest) the host-authoritative state applies; solo, the local state.
    pub fn effective_mask(&self, vehicle_id: u32) -> u8 {
        if self.coop_connected {
            self.host_authoritative.get(&vehicle_id).copied().unwrap_or(0)
        } else {
            self.local_masks.get(&vehicle_id).copied().unwrap_or(0)
        }
    }

    /// Entries to pack into `PlayerState::set_vehicle_lights(...)` for outbound co-op sync.
    pub fn wire_entries(&self, is_host: bool) -> Vec<VehicleLightSync> {
        let mut out = Vec::new();
        if is_host {
            for (&vehicle_id, &mask) in &self.host_authoritative {
                if mask != 0 && out.len() < MAX_VEHICLE_LIGHTS {
                    out.push(VehicleLightSync { vehicle_id, mask });
                }
            }
        } else if let Some(vid) = self.active_driver_vehicle {
            let mask = self.local_masks.get(&vid).copied().unwrap_or(0);
            out.push(VehicleLightSync {
                vehicle_id: vid,
                mask,
            });
        }
        out
    }

    /// Replace lamp reports for vehicles with a host-confirmed remote driver.
    pub fn host_merge_peer_lights(&mut self, peer_entries: &[VehicleLightSync]) {
        let local_driven = self.active_driver_vehicle;
        let mut active = BTreeSet::new();
        for entry in peer_entries {
            if entry.vehicle_id == 0 || Some(entry.vehicle_id) == local_driven {
                continue;
            }
            active.insert(entry.vehicle_id);
            // The confirmed driver owns the switch. Only host physics knows
            // the engaged gear and the resolved service/parking pedals.
            let head = HeadlightMode::from_mask(entry.mask);
            self.local_headlights.insert(entry.vehicle_id, head);
            let pedals = self.local_masks.get(&entry.vehicle_id).copied().unwrap_or(0)
                & (vehicle_light_mask::BRAKE | vehicle_light_mask::REVERSE);
            let mask = head.mask_bits() | pedals;
            if mask == 0 {
                self.host_authoritative.remove(&entry.vehicle_id);
            } else {
                self.host_authoritative.insert(entry.vehicle_id, mask);
            }
        }
        for vid in self.guest_lit_vehicles.difference(&active).copied() {
            if Some(vid) != local_driven {
                let parked = self.local_headlights.get(&vid).copied().unwrap_or_default().mask_bits();
                if parked == 0 {
                    self.host_authoritative.remove(&vid);
                } else {
                    self.host_authoritative.insert(vid, parked);
                }
            }
        }
        self.guest_lit_vehicles = active;
    }

    /// Guest-side application of the host's (peer 0) authoritative vehicle light
    /// snapshot. Every active/lit vehicle from the host is mirrored, including for
    /// late joiners on their very first `PlayerState` packet.
    pub fn guest_apply_host_snapshot(&mut self, host_entries: &[VehicleLightSync]) {
        self.host_authoritative.clear();
        for entry in host_entries {
            if entry.vehicle_id == 0 {
                continue;
            }
            let clean_mask = entry.mask & vehicle_light_mask::KNOWN;
            if clean_mask != 0 {
                self.host_authoritative.insert(entry.vehicle_id, clean_mask);
            }
        }
        // Keep non-driven vehicles' headlight mode aligned with host authority so
        // entering a vehicle with lights left on toggles cleanly from its live state.
        let driven = self.active_driver_vehicle;
        let known_ids: Vec<u32> = self
            .local_headlights
            .keys()
            .chain(self.host_authoritative.keys())
            .copied()
            .collect();
        for vid in known_ids {
            if Some(vid) == driven {
                continue;
            }
            let mask = self.host_authoritative.get(&vid).copied().unwrap_or(0);
            self.local_headlights
                .insert(vid, HeadlightMode::from_mask(mask));
        }
    }

    /// Record a vehicle's local driver/input update and return the newly computed local mask.
    fn update_local_vehicle(
        &mut self,
        vehicle_id: u32,
        driver_is_player: bool,
        has_driver: bool,
        braking: bool,
        reversing: bool,
        pending_toggles: u32,
    ) -> u8 {
        if driver_is_player {
            for _ in 0..pending_toggles {
                self.toggle_headlights(vehicle_id);
            }
        }
        let headlights = self
            .local_headlights
            .get(&vehicle_id)
            .copied()
            .unwrap_or_default();
        let mask = compute_vehicle_light_mask(headlights, has_driver, braking, reversing);
        self.local_masks.insert(vehicle_id, mask);

        if self.coop_connected && self.coop_is_host {
            if driver_is_player || self.guest_lit_vehicles.contains(&vehicle_id) {
                if mask == 0 {
                    self.host_authoritative.remove(&vehicle_id);
                } else {
                    self.host_authoritative.insert(vehicle_id, mask);
                }
            } else if !has_driver {
                // If this vehicle was driven by the host and just vacated, keep any
                // left-on headlights/tail lights while clearing brake/reverse.
                if let Some(prev) = self.host_authoritative.get(&vehicle_id).copied() {
                    let parked = prev & !(vehicle_light_mask::BRAKE | vehicle_light_mask::REVERSE);
                    if parked == 0 {
                        self.host_authoritative.remove(&vehicle_id);
                    } else {
                        self.host_authoritative.insert(vehicle_id, parked);
                    }
                }
            }
        }
        mask
    }
}

/// Compute bike headlight world transform from its `steer` marker (or root fallback)
/// using `+0.22 m` forward along the horizontal fork direction and `-0.12 m` down.
pub fn bike_headlight_transform(
    root_pos: Vec3,
    root_rot: Quat,
    steer_gt: Option<&GlobalTransform>,
    pitch_rad: f32,
) -> Transform {
    let bike_fwd = (root_rot * Vec3::X).normalize_or(Vec3::NEG_Z);
    let bike_up = (root_rot * Vec3::Y).normalize_or(Vec3::Y);
    let (base_pos, aim_fwd) = if let Some(sgt) = steer_gt {
        let (_, steer_rot, steer_pos) = sgt.to_scale_rotation_translation();
        let steer_x = steer_rot * Vec3::X;
        let horiz = (steer_x - bike_up * steer_x.dot(bike_up)).normalize_or(bike_fwd);
        let pos = steer_pos
            + horiz * (BIKE_HEAD_FROM_STEER_FWD_M * UNITS_PER_METRE)
            - bike_up * (BIKE_HEAD_FROM_STEER_DOWN_M * UNITS_PER_METRE);
        (pos, horiz)
    } else {
        let pos = root_pos + bike_fwd * (0.68 * UNITS_PER_METRE) + bike_up * (0.94 * UNITS_PER_METRE);
        (pos, bike_fwd)
    };
    let dir = (aim_fwd * pitch_rad.cos() + bike_up * pitch_rad.sin()).normalize_or(aim_fwd);
    Transform::from_translation(base_pos).looking_to(dir, bike_up)
}

/// Compute bike rear tail/brake light world position from its `wheel_r` marker (or root fallback).
pub fn bike_taillight_position(
    root_pos: Vec3,
    root_rot: Quat,
    wheel_r_gt: Option<&GlobalTransform>,
) -> Vec3 {
    let bike_fwd = (root_rot * Vec3::X).normalize_or(Vec3::NEG_Z);
    let bike_up = (root_rot * Vec3::Y).normalize_or(Vec3::Y);
    if let Some(wgt) = wheel_r_gt {
        wgt.translation()
            - bike_fwd * (BIKE_TAIL_FROM_WHEEL_R_BACK_M * UNITS_PER_METRE)
            + bike_up * (BIKE_TAIL_FROM_WHEEL_R_UP_M * UNITS_PER_METRE)
    } else {
        root_pos - bike_fwd * (1.0 * UNITS_PER_METRE) + bike_up * (0.78 * UNITS_PER_METRE)
    }
}

fn headlight_spec(mode: HeadlightMode, is_bike: bool) -> Option<(LightSpec, f32)> {
    match mode {
        HeadlightMode::Off => None,
        HeadlightMode::Low => Some((
            LightSpec::Spot {
                colour: HEADLIGHT_COLOUR,
                range: HEAD_LOW_RANGE,
                brightness: if is_bike {
                    HEAD_LOW_BRIGHTNESS_BIKE
                } else {
                    HEAD_LOW_BRIGHTNESS_CAR
                },
                inner_deg: if is_bike {
                    HEAD_LOW_INNER_DEG_BIKE
                } else {
                    HEAD_LOW_INNER_DEG_CAR
                },
                outer_deg: if is_bike {
                    HEAD_LOW_OUTER_DEG_BIKE
                } else {
                    HEAD_LOW_OUTER_DEG_CAR
                },
                shadows: true,
                near_ramp: true,
            },
            if is_bike {
                HEAD_LOW_PITCH_RAD_BIKE
            } else {
                HEAD_LOW_PITCH_RAD_CAR
            },
        )),
        HeadlightMode::High => Some((
            LightSpec::Spot {
                colour: HEADLIGHT_COLOUR,
                range: HEAD_HIGH_RANGE,
                brightness: if is_bike {
                    HEAD_HIGH_BRIGHTNESS_BIKE
                } else {
                    HEAD_HIGH_BRIGHTNESS_CAR
                },
                inner_deg: HEAD_HIGH_INNER_DEG,
                outer_deg: HEAD_HIGH_OUTER_DEG,
                shadows: true,
                near_ramp: true,
            },
            HEAD_HIGH_PITCH_RAD,
        )),
    }
}

/// A rear lamp with the sun `day` up (0 none, 1 broad day). [design] By day it shows in its lens: what it cast on the
/// ground at full strength was a flat red patch on the grass.
fn by_day(mut spec: LightSpec, day: f32) -> LightSpec {
    let LightSpec::Spot { brightness, .. } = &mut spec;
    *brightness *= 1.0 - 0.9 * day;
    spec
}

/// The sun's part for [`by_day`]: none indoors, all of it from 14 degrees up. In quarters, for a lamp of a new
/// strength is made anew.
fn sun_up(sky: Option<&crate::sky::SkyState>) -> f32 {
    sky.filter(|s| s.interior.is_none()).map_or(0.0, |s| {
        let (height, _) = crate::sky::sun_height_and_fade(s);
        ((height / 0.25).clamp(0.0, 1.0) * 4.0).round() / 4.0
    })
}

fn tail_spec(mask: u8) -> Option<LightSpec> {
    if mask & vehicle_light_mask::BRAKE != 0 {
        Some(LightSpec::Spot {
            colour: BRAKE_COLOUR,
            range: BRAKE_RANGE,
            brightness: BRAKE_BRIGHTNESS,
            inner_deg: REAR_INNER_DEG,
            outer_deg: REAR_OUTER_DEG,
            shadows: false,
            near_ramp: false,
        })
    } else if mask & vehicle_light_mask::TAIL != 0 {
        Some(LightSpec::Spot {
            colour: TAIL_COLOUR,
            range: TAIL_RANGE,
            brightness: TAIL_BRIGHTNESS,
            inner_deg: REAR_INNER_DEG,
            outer_deg: REAR_OUTER_DEG,
            shadows: false,
            near_ramp: false,
        })
    } else {
        None
    }
}

fn reverse_spec(mask: u8) -> Option<LightSpec> {
    if mask & vehicle_light_mask::REVERSE != 0 {
        Some(LightSpec::Spot {
            colour: REVERSE_COLOUR,
            range: REVERSE_RANGE,
            brightness: REVERSE_BRIGHTNESS,
            inner_deg: REAR_INNER_DEG,
            outer_deg: REAR_OUTER_DEG,
            shadows: false,
            near_ramp: false,
        })
    } else {
        None
    }
}

#[derive(SystemParam)]
pub struct VehicleLightInputs<'w, 's> {
    bridge2d: Option<Res<'w, Phase2dBridge>>,
    vehicles2d: Option<Res<'w, CodemodVehiclesRenderState>>,
    ride: Option<Res<'w, RideToggle>>,
    sky: Option<Res<'w, crate::sky::SkyState>>,
    toggle: Option<ResMut<'w, VehicleLightToggle>>,
    ride_meshes: Query<'w, 's, (
        Entity,
        &'static RideMesh,
        Option<&'static VehicleAssetName>,
        Option<&'static VehicleHandleToken>,
    )>,
}

/// A vehicle model primitive's material name and material handles, for lighting its lenses.
pub type LensPrimData = (
    &'static GltfMaterialName,
    Option<&'static MeshMaterial3d<StandardMaterial>>,
    Option<&'static MeshMaterial3d<CodemodPbrMaterial>>,
);

#[derive(SystemParam)]
pub struct VehicleLightRenderQueries<'w, 's> {
    globals: Query<'w, 's, &'static GlobalTransform>,
    children: Query<'w, 's, &'static Children>,
    lens_prims: Query<'w, 's, LensPrimData>,
    lens_meshes: Query<'w, 's, &'static Mesh3d>,
    light_entities: Query<
        'w,
        's,
        &'static mut Transform,
        With<VehicleLightEntity>,
    >,
    roots: Query<'w, 's, &'static Transform, (Without<VehicleLightEntity>, Without<ChildOf>)>,
}

/// The global transforms are last frame's, but the vehicle's root has already moved this
/// frame: lamps placed from them sit inside the body of a reversing car and hang behind one
/// driving forward. This carries a point of the old pose to the root's pose now.
fn moved_since(old: &GlobalTransform, now: Option<&Transform>) -> Affine3A {
    now.map_or(Affine3A::IDENTITY, |now| now.compute_affine() * old.affine().inverse())
}

fn moved_part(moved: Affine3A, part: &GlobalTransform) -> GlobalTransform {
    GlobalTransform::from(moved * part.affine())
}

struct ActiveVehicleDesc {
    vehicle_id: u32,
    token: Option<HandleToken>,
    label: String,
    root: Entity,
    is_bike: bool,
    driver_is_player: bool,
    has_driver: bool,
    braking: bool,
    reversing: bool,
    fwd: Vec3,
    up: Vec3,
    broken: [bool; 4],
    blackout: bool,
    head_l: Option<Vec3>,
    head_r: Option<Vec3>,
    tail_l: Option<Vec3>,
    tail_r: Option<Vec3>,
    bike_steer: Option<Entity>,
    bike_wheel_r: Option<Entity>,
    root_pos: Vec3,
    root_rot: Quat,
    moved: Affine3A,
}

/// Synchronize all mod vehicle lights (cars & motorcycles), lens emissive glow,
/// change logs, and co-op light state.
pub fn sync_vehicle_lights(
    mut commands: Commands,
    mut state: ResMut<VehicleLightsState>,
    mut inputs: VehicleLightInputs,
    mut queries: VehicleLightRenderQueries,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut pbr_materials: Option<ResMut<Assets<CodemodPbrMaterial>>>,
) {
    let pending_toggles = inputs.toggle.as_deref_mut().map_or(0, VehicleLightToggle::take);
    let mut active: Vec<ActiveVehicleDesc> = Vec::new();
    let mut label_counts: BTreeMap<String, usize> = BTreeMap::new();

    // 1. Collect Phase 2D vehicles (`truck.glb`, `highwayman.glb`, etc.).
    if let (Some(bridge2d), Some(vehicles2d)) =
        (inputs.bridge2d.as_deref(), inputs.vehicles2d.as_deref())
    {
        for item in bridge2d.render_snapshot() {
            let vehicle_id = car_id(item.net);
            let Some(rv) = vehicles2d.get_rendered(item.token) else {
                continue;
            };
            let Ok(root_gt) = queries.globals.get(rv.root) else {
                continue;
            };
            let moved = moved_since(root_gt, queries.roots.get(rv.root).ok());
            let (_, root_rot, root_pos) = moved_part(moved, root_gt).to_scale_rotation_translation();
            let chassis = root_rot * rv.model_rot.conjugate();
            let fwd = chassis * Vec3::NEG_Z;
            let up = chassis * Vec3::Y;
            let marker = |name: &str| -> Option<Vec3> {
                let &(e, _) = rv.parts.get(name)?;
                queries.globals.get(e).ok().map(|part| moved.transform_point3(part.translation()))
            };
            let label = vehicle_label_from_asset(&item.asset, &item.vehicle_key);
            active.push(ActiveVehicleDesc {
                vehicle_id,
                token: Some(item.token),
                label,
                root: rv.root,
                is_bike: false,
                driver_is_player: item.driver_is_player,
                has_driver: item.has_driver,
                braking: item.braking,
                reversing: item.reversing,
                fwd,
                up,
                // Minimum uniform part scale disables a named lamp without
                // losing the mount (missing mounts have separate fallbacks).
                broken: ["light_head_l", "light_head_r", "light_tail_l", "light_tail_r"]
                    .map(|name| item.part_transforms.get(name)
                        .is_some_and(|part| part.local_scale == [0.001; 3])),
                // A master cutout leaves individual lenses and the saved switch alone.
                blackout: item.part_transforms.get("light_power")
                    .is_some_and(|part| part.local_scale == [0.001; 3]),
                head_l: marker("light_head_l"),
                head_r: marker("light_head_r"),
                tail_l: marker("light_tail_l"),
                tail_r: marker("light_tail_r"),
                bike_steer: None,
                bike_wheel_r: None,
                root_pos,
                root_rot,
                moved,
            });
        }
    }

    // 2. Collect motorcycles (`moto.glb` spawned with `RideMesh`).
    let mounted_bike = inputs.ride.as_deref().and_then(RideToggle::lamp_driver_root);
    let bike_braking = inputs.ride.as_deref().is_some_and(RideToggle::is_braking);
    let bike_reversing = inputs.ride.as_deref().is_some_and(RideToggle::is_reversing);
    let mut bikes: Vec<_> = inputs.ride_meshes.iter().collect();
    bikes.sort_by_key(|(e, _, _, _)| *e);
    for (root, ride_mesh, asset_name, token) in bikes {
        let Ok(root_gt) = queries.globals.get(root) else {
            continue;
        };
        let moved = moved_since(root_gt, queries.roots.get(root).ok());
        let (_, root_rot, root_pos) = moved_part(moved, root_gt).to_scale_rotation_translation();
        let fwd = (root_rot * Vec3::X).normalize_or(Vec3::NEG_Z);
        let up = (root_rot * Vec3::Y).normalize_or(Vec3::Y);
        let label = vehicle_label_from_asset(
            asset_name.map_or("moto.glb", |a| a.0.as_str()),
            "moto",
        );
        let ord = {
            let c = label_counts.entry(label.to_ascii_lowercase()).or_insert(0);
            let cur = *c;
            *c += 1;
            cur
        };
        let vehicle_id = inputs.bridge2d.as_deref()
            .and_then(|b| b.bound_ride_key(token?.0))
            .map_or_else(|| vehicle_id_for(&label, ord), |key| crate::vehicle_passengers::mount_seat_id(&key));
        let remote = inputs.ride.as_deref().and_then(|r| r.remote_lamp_signals(root));
        let is_mounted = mounted_bike == Some(root);
        active.push(ActiveVehicleDesc {
            vehicle_id,
            token: token.and_then(|t| HandleToken::new(t.0)),
            label,
            root,
            is_bike: true,
            driver_is_player: is_mounted,
            has_driver: is_mounted || remote.is_some(),
            braking: if is_mounted { bike_braking } else { remote.is_some_and(|s| s.0) },
            reversing: if is_mounted { bike_reversing } else { remote.is_some_and(|s| s.1) },
            fwd,
            up,
            broken: [false; 4],
            blackout: false,
            head_l: None,
            head_r: None,
            tail_l: None,
            tail_r: None,
            bike_steer: ride_mesh.steer,
            bike_wheel_r: ride_mesh.wheel_r,
            root_pos,
            root_rot,
            moved,
        });
    }

    state.active_driver_vehicle = active
        .iter()
        .find(|v| v.driver_is_player)
        .map(|v| v.vehicle_id);

    // 3. Update local masks, compute effective masks, log changes, and build desired light set.
    let mut active_ids: BTreeSet<u32> = BTreeSet::new();
    let mut active_roots: BTreeSet<Entity> = BTreeSet::new();
    let mut desired_lights: BTreeMap<(u32, VehicleLightSlot), (Transform, LightSpec)> =
        BTreeMap::new();

    let mut lenses = BTreeMap::new();
    for v in &active {
        active_ids.insert(v.vehicle_id);
        active_roots.insert(v.root);

        let identity = (v.root, v.token);
        let authority = !state.coop_connected || state.coop_is_host;
        let bridge = inputs.bridge2d.as_deref();
        if !authority {
            state.light_roots.remove(&v.vehicle_id);
        } else if state.light_roots.insert(v.vehicle_id, identity) != Some(identity) {
            if let Some(saved) = bridge.zip(v.token)
                .and_then(|(bridge, token)| bridge.object_headlight_mode(token))
            {
                let mode = HeadlightMode::from_saved(saved);
                state.local_headlights.insert(v.vehicle_id, mode);
                if state.coop_is_host && !state.guest_lit_vehicles.contains(&v.vehicle_id) {
                    if mode == HeadlightMode::Off {
                        state.host_authoritative.remove(&v.vehicle_id);
                    } else {
                        state.host_authoritative.insert(v.vehicle_id, mode.mask_bits());
                    }
                }
            }
        }
        let local_mask = state.update_local_vehicle(
            v.vehicle_id,
            v.driver_is_player,
            v.has_driver,
            v.braking,
            v.reversing,
            if v.driver_is_player {
                pending_toggles
            } else {
                0
            },
        );
        let save_switch = (v.driver_is_player && pending_toggles != 0)
            || state.guest_lit_vehicles.contains(&v.vehicle_id);
        if authority && save_switch {
            if let (Some(bridge), Some(token)) = (bridge, v.token) {
                let mode = HeadlightMode::from_mask(local_mask).saved();
                if bridge.object_headlight_mode(token).is_some_and(|old| old != mode) {
                    bridge.set_object_headlight_mode(token, mode);
                }
            }
        }
        let mask = if v.blackout { 0 } else { state.effective_mask(v.vehicle_id) };

        // Log on change: "mod vehicle lights: <vehicle> head=<off|low|high> brake=<0|1>".
        let log_key = mask;
        let prev_logged = state.last_logged.get(&v.vehicle_id).copied().unwrap_or(0);
        if log_key != prev_logged {
            state.last_logged.insert(v.vehicle_id, log_key);
            let head = HeadlightMode::from_mask(mask);
            let brake = (mask & vehicle_light_mask::BRAKE) != 0;
            info!(
                "mod vehicle lights: {} head={} brake={} reverse={}",
                v.label,
                head.as_str(),
                u8::from(brake),
                u8::from(mask & vehicle_light_mask::REVERSE != 0),
            );
        }

        // With independent islands in one primitive keep the authored glass,
        // hiding only the broken outer lenses. Otherwise use the marker fallback.
        let mut broken = v.broken;
        let mut authored = false;
        if let (Some(left), Some(right), Some(meshes)) = (v.head_l, v.head_r, meshes.as_deref_mut()) {
            if left.distance_squared(right) > 1.0 {
                let entry = state.head_glass.entry(v.root).or_insert_with(|| {
                    HeadGlass::find(v, [left, right], &queries, meshes)
                });
                if let Some(head) = entry {
                    if queries.lens_meshes.contains(head.entity)
                        && head.sync([broken[0], broken[1]], &mut commands, meshes)
                    {
                        broken[0] = false;
                        broken[1] = false;
                        authored = true;
                    }
                }
            }
        }
        let glass = shared_glass(mask, broken);
        let needs_lens_update = state.applied_lens_masks.get(&v.root).copied() != Some(glass);
        if needs_lens_update {
            apply_lens_emissive(
                v.root,
                glass,
                &queries.children,
                &queries.lens_prims,
                materials.as_deref_mut(),
                pbr_materials.as_deref_mut(),
            );
            state.applied_lens_masks.insert(v.root, glass);
        }

        // Place light entities for this vehicle.
        let head_mode = HeadlightMode::from_mask(mask);
        if let Some((spec, pitch)) = headlight_spec(head_mode, v.is_bike) {
            if v.is_bike {
                let steer_gt = v.bike_steer.and_then(|e| queries.globals.get(e).ok())
                    .map(|part| moved_part(v.moved, part));
                let tf = bike_headlight_transform(v.root_pos, v.root_rot, steer_gt.as_ref(), pitch);
                desired_lights.insert((v.vehicle_id, VehicleLightSlot::HeadCenter), (tf, spec));
            } else {
                let dir = (v.fwd * pitch.cos() + v.up * pitch.sin()).normalize_or(v.fwd);
                for (i, slot, mount) in [
                    (0, VehicleLightSlot::HeadLeft, v.head_l),
                    (1, VehicleLightSlot::HeadRight, v.head_r),
                ] {
                    if let Some(pos) = mount.filter(|_| !v.broken[i]) {
                        let tf = Transform::from_translation(pos + v.fwd * CAR_HEAD_FWD_OFFSET)
                            .looking_to(dir, v.up);
                        let key = (v.vehicle_id, slot);
                        desired_lights.insert(key, (tf, spec));
                        if !authored {
                            lenses.insert(key, (pos + v.fwd * 1.2, head_mode.mask_bits(), 5.0));
                        }
                    }
                }
                // Fallback if a custom car glTF lacks light_head_l/r markers.
                if v.head_l.is_none() && v.head_r.is_none() {
                    let pos = v.root_pos
                        + v.fwd * (2.2 * UNITS_PER_METRE)
                        + v.up * (0.9 * UNITS_PER_METRE);
                    let tf = Transform::from_translation(pos).looking_to(dir, v.up);
                    desired_lights
                        .insert((v.vehicle_id, VehicleLightSlot::HeadCenter), (tf, spec));
                }
            }
        }

        // Rear lamps aim backwards, pitched down.
        let rear_dir = (-v.fwd * REAR_PITCH_RAD.cos() + v.up * REAR_PITCH_RAD.sin()).normalize_or(-v.fwd);
        let rear_tf = |pos: Vec3| Transform::from_translation(pos).looking_to(rear_dir, v.up);
        let day = sun_up(inputs.sky.as_deref());
        if let Some(spec) = tail_spec(mask).map(|spec| by_day(spec, day)) {
            if v.is_bike {
                let wheel_gt = v.bike_wheel_r.and_then(|e| queries.globals.get(e).ok())
                    .map(|part| moved_part(v.moved, part));
                let pos = bike_taillight_position(v.root_pos, v.root_rot, wheel_gt.as_ref());
                desired_lights.insert(
                    (v.vehicle_id, VehicleLightSlot::TailCenter),
                    (rear_tf(pos), spec),
                );
            } else {
                for (i, slot, mount) in [
                    (2, VehicleLightSlot::TailLeft, v.tail_l),
                    (3, VehicleLightSlot::TailRight, v.tail_r),
                ] {
                    if let Some(pos) = mount.filter(|_| !v.broken[i]) {
                        let key = (v.vehicle_id, slot);
                        let signal = if mask & vehicle_light_mask::BRAKE != 0 {
                            vehicle_light_mask::BRAKE
                        } else {
                            vehicle_light_mask::TAIL
                        };
                        desired_lights.insert(key, (rear_tf(pos - v.fwd * CAR_TAIL_BACK_OFFSET), spec));
                        lenses.insert(key, (pos - v.fwd * 1.2, signal, 3.6));
                    }
                }
                if v.tail_l.is_none() && v.tail_r.is_none() {
                    let pos = v.root_pos
                        - v.fwd * (2.2 * UNITS_PER_METRE)
                        + v.up * (0.8 * UNITS_PER_METRE);
                    desired_lights.insert(
                        (v.vehicle_id, VehicleLightSlot::TailCenter),
                        (rear_tf(pos), spec),
                    );
                }
            }
        }

        if let Some(spec) = reverse_spec(mask).map(|spec| by_day(spec, day)) {
            if v.tail_l.is_some() || v.tail_r.is_some() {
                let right = v.fwd.cross(v.up);
                for (i, slot, mount, inward) in [
                    (2, VehicleLightSlot::Reverse, v.tail_l, right),
                    (3, VehicleLightSlot::ReverseRight, v.tail_r, -right),
                ] {
                    if let Some(pos) = mount.filter(|_| !v.broken[i]) {
                        let key = (v.vehicle_id, slot);
                        let white = pos + inward * (0.12 * UNITS_PER_METRE);
                        desired_lights.insert(key, (rear_tf(white - v.fwd * CAR_REVERSE_BACK_OFFSET), spec));
                        lenses.insert(key, (white - v.fwd * 1.5, vehicle_light_mask::REVERSE, 3.2));
                    }
                }
            } else {
                let pos = if v.is_bike {
                    let wheel = v.bike_wheel_r.and_then(|e| queries.globals.get(e).ok())
                        .map(|part| moved_part(v.moved, part));
                    bike_taillight_position(v.root_pos, v.root_rot, wheel.as_ref())
                        - v.up * (0.04 * UNITS_PER_METRE)
                } else {
                    v.root_pos - v.fwd * (2.3 * UNITS_PER_METRE) + v.up * (0.75 * UNITS_PER_METRE)
                };
                desired_lights.insert((v.vehicle_id, VehicleLightSlot::Reverse), (rear_tf(pos), spec));
            }
        }
    }

    // Clean up lens/log state for despawned vehicles.
    state.applied_lens_masks.retain(|root, _| active_roots.contains(root));
    state.head_glass.retain(|root, _| active_roots.contains(root));
    state.light_roots.retain(|vid, _| active_ids.contains(vid));
    state.last_logged.retain(|vid, _| active_ids.contains(vid));
    if state.coop_is_host {
        state.host_authoritative.retain(|vid, _| active_ids.contains(vid));
    }

    // 4. Reconcile spawned light entities: despawn stale, update in place, or spawn new.
    let stale_keys: Vec<(u32, VehicleLightSlot)> = state
        .spawned_lights
        .keys()
        .copied()
        .filter(|k| !desired_lights.contains_key(k))
        .collect();
    for key in stale_keys {
        if let Some((entity, _, _)) = state.spawned_lights.remove(&key) {
            commands.entity(entity).try_despawn();
        }
    }

    for (key, (tf, spec)) in desired_lights {
        if let Some((entity, existing_spec, cap)) = state.spawned_lights.get_mut(&key) {
            // A mode change also replaces its child lens. In steady state
            // only the parent transform moves.
            if *existing_spec == spec && *cap == lenses.contains_key(&key) {
                if let Ok(mut t) = queries.light_entities.get_mut(*entity) {
                    *t = tf;
                    continue;
                }
            }
            commands.entity(*entity).try_despawn();
            state.spawned_lights.remove(&key);
        }

        let (vehicle_id, slot) = key;
        let LightSpec::Spot { colour, range, brightness, inner_deg, outer_deg, shadows, near_ramp } =
            spec;
        let mut light = vehicle_spot_light(colour, range, brightness, inner_deg, outer_deg, shadows);
        // The flag the lighting shader knows a light with a near ramp by (`nvf_flashlight_near`).
        light.affects_lightmapped_mesh_diffuse = !near_ramp;
        let e = commands.spawn((
            Name::new(format!("VehicleLight({vehicle_id:#x},{slot:?})")),
            VehicleLightEntity { vehicle_id, slot },
            tf,
            crate::place_layers::SlotAware,
            light,
        ));
        let parent = e.id();
        state.spawned_lights.insert(key, (parent, spec, lenses.contains_key(&key)));
        if let (Some(&(pos, signal, radius)), Some(meshes), Some(mats)) =
            (lenses.get(&key), meshes.as_deref_mut(), materials.as_deref_mut())
        {
            // Some models use one glass atlas for windows and lamps. Use a
            // shallow luminous cap at each mount without lighting the windows.
            let mesh = state.lens_mesh.get_or_insert_with(||
                meshes.add(Sphere::new(1.0).mesh().uv(16, 8))).clone();
            let mat = state.lens_materials.entry(signal).or_insert_with(|| {
                let kind = match signal {
                    vehicle_light_mask::REVERSE => LensKind::Reverselight,
                    vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE => LensKind::Taillight,
                    _ => LensKind::Headlight,
                };
                mats.add(StandardMaterial {
                    base_color: Color::BLACK,
                    emissive: lens_emissive(kind, signal),
                    ..default()
                })
            }).clone();
            commands.spawn((
                Mesh3d(mesh),
                MeshMaterial3d(mat),
                Transform::from_translation(tf.rotation.inverse() * (pos - tf.translation))
                    .with_scale(Vec3::new(radius, radius, 1.0)),
                ChildOf(parent),
                crate::place_layers::SlotAware,
                bevy::light::NotShadowCaster,
            ));
        }
    }
}

struct HeadGlass {
    entity: Entity,
    original: Handle<Mesh>,
    groups: [Vec<u32>; 3], // left mount, right mount, unmarked glass
    hidden: [bool; 2],
}

impl HeadGlass {
    fn find(v: &ActiveVehicleDesc, mounts: [Vec3; 2], q: &VehicleLightRenderQueries, meshes: &Assets<Mesh>) -> Option<Self> {
        let mut heads = q.children.iter_descendants(v.root).filter(|&e| {
            q.lens_prims.get(e).is_ok_and(|(name, _, _)| LensKind::from_material_name(&name.0) == Some(LensKind::Headlight))
        });
        let entity = heads.next()?;
        if heads.next().is_some() { return None; }
        let original = q.lens_meshes.get(entity).ok()?.0.clone();
        let mesh = meshes.get(&original)?;
        let at = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
        let place = v.moved * q.globals.get(entity).ok()?.affine();
        let axis = (mounts[1] - mounts[0]).normalize();
        let x = |p: Vec3| (p - mounts[0]).dot(axis);
        let sides: Vec<_> = at.iter().map(|&p| x(place.transform_point3(Vec3::from_array(p)))).collect();
        let groups = Self::split(&sides, x(mounts[1]), crate::surface_draw::rest::triangles(mesh, at.len()))?;
        Some(Self { entity, original, groups, hidden: [false; 2] })
    }

    fn split(sides: &[f32], span: f32, triangles: impl Iterator<Item = [usize; 3]>) -> Option<[Vec<u32>; 3]> {
        // [hypothesis] The four lenses have roughly 170 mm pitch within
        // each pair. Reject ambiguous geometry and use the stock marker fallback.
        let reach = 0.085 * UNITS_PER_METRE;
        if !span.is_finite() || span <= 6. * reach { return None; }
        let band = |x: f32| {
            if x.abs() < reach { Some(0usize) }
            else if (span - x).abs() < reach { Some(1) }
            else if (reach..3. * reach).contains(&x) { Some(2) }
            else if (reach..3. * reach).contains(&(span - x)) { Some(3) }
            else { None }
        };
        let mut groups: [Vec<u32>; 3] = Default::default();
        let mut inner = [false; 2];
        for tri in triangles {
            let side = band(sides[tri[0]])?;
            if tri.iter().any(|&i| band(sides[i]) != Some(side)) { return None; }
            if side >= 2 { inner[side - 2] = true; }
            groups[side.min(2)].extend(tri.map(|i| i as u32));
        }
        (inner == [true; 2] && groups.iter().all(|g| !g.is_empty())).then_some(groups)
    }

    fn sync(&mut self, broken: [bool; 2], commands: &mut Commands, meshes: &mut Assets<Mesh>) -> bool {
        if self.hidden == broken { return true; }
        let handle = if broken == [false; 2] {
            self.original.clone()
        } else {
            let Some(mesh) = meshes.get(&self.original) else { return false };
            let indices = visible_glass(&self.groups, broken);
            meshes.add(mesh.clone().with_inserted_indices(bevy::mesh::Indices::U32(indices)))
        };
        commands.entity(self.entity).insert(Mesh3d(handle));
        self.hidden = broken;
        true
    }
}

fn visible_glass(groups: &[Vec<u32>; 3], broken: [bool; 2]) -> Vec<u32> {
    groups.iter().zip([broken[0], broken[1], false])
        .filter(|(_, hidden)| !hidden).flat_map(|(g, _)| g.iter().copied()).collect()
}

#[test]
fn vehicle_twin_lenses_keep_both_inner_lamps_and_restore() {
    let x = [0., 1., 5., 12., 13., 14., 105., 106., 107., 115., 118., 120.];
    let tris = [[0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11]];
    let groups = HeadGlass::split(&x, 120., tris.into_iter()).unwrap();
    for (left, right, keep) in [
        (true, false, vec![9, 10, 11, 3, 4, 5, 6, 7, 8]),
        (false, true, vec![0, 1, 2, 3, 4, 5, 6, 7, 8]),
        (true, true, vec![3, 4, 5, 6, 7, 8]),
    ] {
        assert_eq!(visible_glass(&groups, [left, right]), keep);
    }
    assert_eq!(visible_glass(&groups, [false; 2]).len(), 12);
    assert!(HeadGlass::split(&x, 120., [tris[0], tris[3]].into_iter()).is_none());
    assert!(HeadGlass::split(&x, 120., tris.into_iter().chain([[1, 2, 3]])).is_none());
    // An unbroken centre strip is not two independent inner lamps.
    assert!(HeadGlass::split(&x, 120., tris.into_iter().chain([[3, 4, 6]])).is_none());
    let mut outside = x;
    outside[4] = -25.;
    assert!(HeadGlass::split(&outside, 120., tris.into_iter()).is_none());
}

fn shared_glass(mut mask: u8, broken: [bool; 4]) -> u8 {
    if broken[0] || broken[1] {
        mask &= !(vehicle_light_mask::HEAD_LOW | vehicle_light_mask::HEAD_HIGH);
    }
    if broken[2] || broken[3] {
        mask &= !(vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE | vehicle_light_mask::REVERSE);
    }
    mask
}

#[test]
fn vehicle_smashed_shared_glass_cannot_glow_through_a_dead_mount() {
    let head = vehicle_light_mask::HEAD_LOW;
    let rear = vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE | vehicle_light_mask::REVERSE;
    assert_eq!(shared_glass(head | rear, [true, false, false, false]), rear);
    assert_eq!(shared_glass(head | rear, [false, false, false, true]), head);
    assert_eq!(shared_glass(head | rear, [false; 4]), head | rear);
}

fn apply_lens_emissive(
    root: Entity,
    mask: u8,
    children: &Query<&Children>,
    lens_prims: &Query<LensPrimData>,
    mut materials: Option<&mut Assets<StandardMaterial>>,
    mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
) {
    let mut visit = |entity: Entity| {
        let Ok((mat_name, std_h, pbr_h)) = lens_prims.get(entity) else {
            return;
        };
        let Some(kind) = LensKind::from_material_name(&mat_name.0) else {
            return;
        };
        let emissive = lens_emissive(kind, mask);
        if let (Some(MeshMaterial3d(h)), Some(mats)) = (std_h, materials.as_deref_mut()) {
            if let Some(mut mat) = mats.get_mut(h) {
                mat.emissive = emissive;
            }
        }
        if let (Some(MeshMaterial3d(h)), Some(pbr_mats)) = (pbr_h, pbr_materials.as_deref_mut()) {
            if let Some(mut mat) = pbr_mats.get_mut(h) {
                mat.base.emissive = emissive;
            }
        }
    };
    visit(root);
    for desc in children.iter_descendants(root) {
        visit(desc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_headlights_cycles_off_low_high_off_and_sets_mask() {
        let mut st = VehicleLightsState::default();
        let vid = vehicle_id_for("truck", 0);
        assert_eq!(st.effective_mask(vid), 0);

        // First toggle -> Low beam + tail lights.
        let m1 = st.update_local_vehicle(vid, true, true, false, false, 1);
        assert_eq!(m1, vehicle_light_mask::HEAD_LOW | vehicle_light_mask::TAIL);
        assert_eq!(HeadlightMode::from_mask(m1), HeadlightMode::Low);

        // Second toggle -> High beam + tail lights.
        let m2 = st.update_local_vehicle(vid, true, true, false, false, 1);
        assert_eq!(m2, vehicle_light_mask::HEAD_HIGH | vehicle_light_mask::TAIL);
        assert_eq!(HeadlightMode::from_mask(m2), HeadlightMode::High);

        // Third toggle -> Off.
        let m3 = st.update_local_vehicle(vid, true, true, false, false, 1);
        assert_eq!(m3, 0);
        assert_eq!(HeadlightMode::from_mask(m3), HeadlightMode::Off);
    }

    #[test]
    fn rear_lamps_are_wide_spots_not_point_lights() {
        for mask in [
            vehicle_light_mask::TAIL,
            vehicle_light_mask::BRAKE,
            vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE,
        ] {
            match tail_spec(mask) {
                Some(LightSpec::Spot { inner_deg, outer_deg, .. }) => {
                    assert!(outer_deg >= 60.0 && inner_deg < outer_deg);
                }
                other => panic!("tail/brake must be a spot light, got {other:?}"),
            }
        }
        assert!(matches!(reverse_spec(vehicle_light_mask::REVERSE), Some(LightSpec::Spot { .. })));
        assert!(tail_spec(0).is_none());
        // By day next to nothing is cast; at night all of it.
        let brake = tail_spec(vehicle_light_mask::BRAKE).unwrap();
        assert_eq!(by_day(brake, 0.0), brake);
        let LightSpec::Spot { brightness, .. } = by_day(brake, 1.0);
        assert!(brightness < 0.1 * BRAKE_BRIGHTNESS + 1e-4, "{brightness}");
        assert_eq!(sun_up(None), 0.0);
        // Aimed backwards and down.
        const { assert!(REAR_PITCH_RAD < 0.0) };
    }

    #[test]
    fn high_beam_reaches_further_than_low_and_only_headlamps_take_the_near_ramp() {
        for bike in [false, true] {
            let spot = |mode| {
                let (LightSpec::Spot { range, brightness, inner_deg, outer_deg, near_ramp, .. }, _) =
                    headlight_spec(mode, bike).unwrap();
                assert!(near_ramp && inner_deg < outer_deg);
                (range, brightness, outer_deg)
            };
            let (low, high) = (spot(HeadlightMode::Low), spot(HeadlightMode::High));
            assert!(high.0 > low.0 && high.1 > low.1, "{low:?} {high:?}");
        }
        for spec in [
            tail_spec(vehicle_light_mask::BRAKE),
            reverse_spec(vehicle_light_mask::REVERSE),
        ] {
            assert!(matches!(spec, Some(LightSpec::Spot { near_ramp: false, .. })), "{spec:?}");
        }
    }

    #[test]
    fn a_cars_low_beam_never_gives_an_oncoming_driver_more_than_its_high_beam() {
        // What one lamp puts on a point `ahead`, `across` and `up` metres from it, as the display-value
        // light does: the cone (squared, as Bevy's spot lights fall off) times the game's falloff.
        let on = |mode, ahead: f32, across: f32, up: f32| {
            let (LightSpec::Spot { range, brightness, inner_deg, outer_deg, near_ramp, .. }, pitch) =
                headlight_spec(mode, false).unwrap();
            let to = Vec3::new(ahead, up, across) * UNITS_PER_METRE;
            let axis = Vec3::new(pitch.cos(), pitch.sin(), 0.0);
            let (cos_inner, cos_outer) = (inner_deg.to_radians().cos(), outer_deg.to_radians().cos());
            let cone = ((axis.dot(to.normalize()) - cos_outer) / (cos_inner - cos_outer)).clamp(0.0, 1.0);
            let falloff = crate::lights::display_shader::display_attenuation(to.length(), range, near_ramp);
            brightness * cone * cone * falloff
        };
        // The oncoming lane: 8 to 60 m ahead, 2.5 to 5 m over, an eye up to 0.8 m above the lamp.
        for ahead in (8..=60).map(|m| m as f32) {
            for across in [2.5, 3.0, 3.5, 4.0, 4.5, 5.0] {
                for up in [0.0, 0.2, 0.4, 0.6, 0.8] {
                    let low = on(HeadlightMode::Low, ahead, across, up);
                    let high = on(HeadlightMode::High, ahead, across, up);
                    assert!(low <= high, "{ahead} {across} {up}: low {low} high {high}");
                }
            }
        }
    }

    #[test]
    fn brake_and_reverse_follow_driver_inputs_and_turn_off_when_unoccupied() {
        let mut st = VehicleLightsState::default();
        let vid = vehicle_id_for("highwayman", 0);

        // Parked vehicle with brake held by physics parking clamp: lights stay off.
        let parked_off = st.update_local_vehicle(vid, false, false, true, false, 0);
        assert_eq!(parked_off, 0);

        // Driver enters and brakes with headlights off -> brake lights light up.
        let braking = st.update_local_vehicle(vid, true, true, true, false, 0);
        assert_eq!(braking, vehicle_light_mask::BRAKE);

        // Driver reverses -> reverse light turns on.
        let reversing = st.update_local_vehicle(vid, true, true, false, true, 0);
        assert_eq!(reversing, vehicle_light_mask::REVERSE);

        // Driver turns headlights on, brakes, then exits -> brake turns off, headlights stay left on.
        let lit_braking = st.update_local_vehicle(vid, true, true, true, false, 1);
        assert_eq!(
            lit_braking,
            vehicle_light_mask::HEAD_LOW | vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE
        );
        let left_on = st.update_local_vehicle(vid, false, false, true, true, 0);
        assert_eq!(
            left_on,
            vehicle_light_mask::HEAD_LOW | vehicle_light_mask::TAIL
        );
    }

    #[test]
    fn lens_materials_glow_for_off_low_high_and_brake() {
        assert_eq!(lens_emissive(LensKind::Headlight, 0), LinearRgba::BLACK);
        let low = lens_emissive(LensKind::Headlight, vehicle_light_mask::HEAD_LOW);
        let high = lens_emissive(LensKind::Headlight, vehicle_light_mask::HEAD_HIGH);
        assert!(low.red > 1.0 && high.red > low.red);

        assert_eq!(lens_emissive(LensKind::Taillight, 0), LinearRgba::BLACK);
        let tail = lens_emissive(LensKind::Taillight, vehicle_light_mask::TAIL);
        let brake = lens_emissive(
            LensKind::Taillight,
            vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE,
        );
        assert!(tail.red > 0.1 && brake.red > tail.red * 10.0);

        assert_eq!(
            lens_emissive(LensKind::Brakelight, vehicle_light_mask::TAIL),
            LinearRgba::BLACK
        );
        assert!(lens_emissive(LensKind::Brakelight, vehicle_light_mask::BRAKE).red > 3.0);
    }

    #[test]
    fn coop_host_authoritative_sync_reaches_clients_and_late_joiners() {
        let truck = vehicle_id_for("truck", 0);
        let moto = vehicle_id_for("moto", 0);

        // Guest 1 drives truck and turns on low beams + brakes.
        let mut guest1 = VehicleLightsState::default();
        guest1.set_coop_role::<true>(true, false);
        guest1.active_driver_vehicle = Some(truck);
        guest1.update_local_vehicle(truck, true, true, true, false, 1);
        let guest1_wire = guest1.wire_entries(false);
        assert_eq!(
            guest1_wire,
            vec![VehicleLightSync {
                vehicle_id: truck,
                mask: vehicle_light_mask::HEAD_LOW
                    | vehicle_light_mask::TAIL
                    | vehicle_light_mask::BRAKE,
            }]
        );

        // Host drives moto on high beams, merges guest1's state, and publishes authoritative list.
        let mut host = VehicleLightsState::default();
        host.set_coop_role::<true>(true, true);
        host.active_driver_vehicle = Some(moto);
        host.update_local_vehicle(moto, true, true, false, false, 2);
        // Guest cannot invent reverse or suppress a host-observed brake.
        host.update_local_vehicle(truck, false, true, true, false, 0);
        let mut request = guest1_wire;
        request[0].mask = vehicle_light_mask::HEAD_LOW | vehicle_light_mask::REVERSE;
        host.host_merge_peer_lights(&request);
        let host_wire = host.wire_entries(true);
        assert_eq!(host_wire.len(), 2);

        // Round-trip through nvf-coop PlayerState wire format and deliver to a late joiner.
        let mut ps = nvf_coop::net::PlayerState::at(
            nvf_coop::net::Place::Exterior(0xA001),
            [0.0, 0.0, 0.0],
            0.0,
        );
        ps.set_vehicle_lights(&host_wire);
        assert_eq!(ps.vehicle_lights(), host_wire.as_slice());

        let mut late_joiner = VehicleLightsState::default();
        late_joiner.set_coop_role::<true>(true, false);
        late_joiner.guest_apply_host_snapshot(ps.vehicle_lights());
        assert_eq!(
            late_joiner.effective_mask(truck),
            vehicle_light_mask::HEAD_LOW | vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE
        );
        assert_eq!(
            late_joiner.effective_mask(moto),
            vehicle_light_mask::HEAD_HIGH | vehicle_light_mask::TAIL
        );

        // The same guest report remains in flight while the host shifts.
        host.update_local_vehicle(truck, false, true, false, true, 0);
        host.host_merge_peer_lights(&request);
        guest1.guest_apply_host_snapshot(&host.wire_entries(true));
        assert_eq!(guest1.effective_mask(truck), HeadlightMode::Low.mask_bits() | vehicle_light_mask::REVERSE);
        host.update_local_vehicle(truck, false, false, false, false, 0);
        host.host_merge_peer_lights(&[]);
        late_joiner.guest_apply_host_snapshot(&host.wire_entries(true));
        assert_eq!(late_joiner.effective_mask(truck), HeadlightMode::Low.mask_bits());
        assert_ne!(late_joiner.effective_mask(moto), 0);
    }

    #[test]
    fn a_guests_switch_persists() {
        let mut host = VehicleLightsState::default();
        host.toggle_headlights(7);
        host.update_local_vehicle(7, false, false, false, false, 0);
        host.set_coop_role::<true>(true, true);
        let parked = host.effective_mask(7);
        assert_ne!(parked, 0);
        host.host_merge_peer_lights(&[VehicleLightSync { vehicle_id: 7, mask: 0 }]);
        assert_eq!(host.effective_mask(7), 0);
        host.host_merge_peer_lights(&[]);
        assert_eq!(host.effective_mask(7), 0);
    }

    #[test]
    fn bike_headlight_uses_steer_marker_with_forward_offset() {
        let steer_gt = GlobalTransform::from_translation(Vec3::new(32.0, 74.0, 0.0));
        let tf = bike_headlight_transform(Vec3::ZERO, Quat::IDENTITY, Some(&steer_gt), 0.0);
        // Bike local +X is forward, +Y is up.
        let expected_x = 32.0 + BIKE_HEAD_FROM_STEER_FWD_M * UNITS_PER_METRE;
        let expected_y = 74.0 - BIKE_HEAD_FROM_STEER_DOWN_M * UNITS_PER_METRE;
        assert!((tf.translation.x - expected_x).abs() < 1e-3);
        assert!((tf.translation.y - expected_y).abs() < 1e-3);
        // SpotLight looks down local -Z -> should point along +X (bike forward).
        assert!(tf.forward().as_vec3().x > 0.99);
    }

    #[test]
    fn lamps_follow_a_root_moved_since_the_last_frame() {
        let old = GlobalTransform::from(Transform::from_xyz(100.0, 0.0, 0.0).with_scale(Vec3::splat(70.0)));
        let now = Transform::from_xyz(130.0, 0.0, 0.0).with_scale(Vec3::splat(70.0));
        let moved = moved_since(&old, Some(&now));
        let lamp = moved.transform_point3(Vec3::new(100.0, 40.0, -90.0));
        assert!(lamp.abs_diff_eq(Vec3::new(130.0, 40.0, -90.0), 0.01), "{lamp:?}");
        assert_eq!(moved_since(&old, None), Affine3A::IDENTITY);
    }

    #[test]
    fn sync_system_spawns_lights_and_updates_lens_emissive_on_bike() {
        let mut app = App::new();
        app.init_resource::<VehicleLightsState>()
            .init_resource::<VehicleLightToggle>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync_vehicle_lights);

        let head_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let tail_mat = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());

        let rider = app.world_mut().spawn(GlobalTransform::IDENTITY).id();
        let steer = app
            .world_mut()
            .spawn(GlobalTransform::from_translation(Vec3::new(32.0, 74.0, 0.0)))
            .id();
        let wheel_r = app
            .world_mut()
            .spawn(GlobalTransform::from_translation(Vec3::new(-53.0, 24.0, 0.0)))
            .id();
        let root = app
            .world_mut()
            .spawn((
                GlobalTransform::IDENTITY,
                RideMesh {
                    rider,
                    seat_rear: None,
                    steer: Some(steer),
                    grip_l: None,
                    grip_r: None,
                    peg_l: None,
                    peg_r: None,
                    wheel_f: None,
                    wheel_r: Some(wheel_r),
                    display_name: None,
                    stand: None,
                },
                VehicleAssetName("assets/meshes/moto.glb".into()),
            ))
            .id();
        app.world_mut().spawn((
            GltfMaterialName("headlight_glass".into()),
            MeshMaterial3d(head_mat.clone()),
            ChildOf(root),
        ));
        app.world_mut().spawn((
            GltfMaterialName("taillight_glass".into()),
            MeshMaterial3d(tail_mat.clone()),
            ChildOf(root),
        ));

        // Simulate host-synced low beam + brake on the bike.
        let vid = vehicle_id_for("moto", 0);
        app.world_mut()
            .resource_mut::<VehicleLightsState>()
            .set_coop_role::<true>(true, false);
        app.world_mut()
            .resource_mut::<VehicleLightsState>()
            .guest_apply_host_snapshot(&[VehicleLightSync {
                vehicle_id: vid,
                mask: vehicle_light_mask::HEAD_LOW
                    | vehicle_light_mask::TAIL
                    | vehicle_light_mask::BRAKE,
            }]);

        app.update();

        let spots = app
            .world_mut()
            .query_filtered::<&SpotLight, With<VehicleLightEntity>>()
            .iter(app.world())
            .count();
        let points = app
            .world_mut()
            .query_filtered::<&PointLight, With<VehicleLightEntity>>()
            .iter(app.world())
            .count();
        assert_eq!(spots, 2, "bike spawns a front headlight SpotLight and a rear tail/brake SpotLight");
        assert_eq!(points, 0, "no vehicle lamp is a PointLight");

        let mats = app.world().resource::<Assets<StandardMaterial>>();
        assert!(mats.get(&head_mat).unwrap().emissive.red > 1.0);
        // The braking glow (deeper than it was: the tone curve flattens bright pure red).
        let braking = lens_emissive(LensKind::Taillight, vehicle_light_mask::TAIL | vehicle_light_mask::BRAKE);
        assert_eq!(mats.get(&tail_mat).unwrap().emissive, braking);
    }
}
