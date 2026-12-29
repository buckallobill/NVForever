//! Kinematic rides for Phase 2A meshes with a rider marker. The mesh root owns the
//! pose. As with Phase 2D, the character controller follows a world-space hold,
//! so neither the player nor the camera becomes a child of the mod's scene.

use crate::activate::{outcome::Action, pick, Target, Targeted};
use crate::bindings::{Control, ControlInput};
use crate::codemod_p2b::{movement_axes, ControlConsumeState};
use crate::codemod_p2d::{find_safe_dismount_spot, place_dismounted_player};
use crate::coop_vehicle_seats::{PartsWire, VehicleParts, WheelMotion, BARS_MOST};
use crate::control::{ControlLocks, Crosshair, PlayerControl, Pov};
use crate::falls::Fell;
use crate::furniture::PlayerSeat;
use crate::phys::PhysState;
use crate::player::Player;
use crate::ride_wobble::{toward_left, Wobble};
use crate::script::ScriptState;
use crate::{space, PlaySet, PlayState};
use bevy::app::{RunFixedMainLoop, RunFixedMainLoopSystems};
use bevy::camera::primitives::Aabb;
use bevy::math::Affine3A;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2d::{CrashTolerance, RideFeel, RideRise, UseState};
use fnv_phys::rig_collision::RigFilter;
use fnv_sim::FormId;
use std::f32::consts::FRAC_PI_2;

// [design] Game units and seconds. Top speed about 10 m/s, with gentler steering at speed.
const UNITS_PER_M: f32 = 70.0;
/// Reference top speed the handling model was tuned and unit-tested at (10 m/s).
const MAX_SPEED: f32 = 700.0;
/// [owner-feel 12-17] Top speed in play: 10 m/s was too slow for real jumps. 28 m/s, ~100 km/h.
/// `bike speed <u/s>` still overrides it.
const DEFAULT_TOP_SPEED: f32 = 1960.0;
const REVERSE_SPEED: f32 = 70.0;
const REVERSE_ACCEL: f32 = 210.0;
const REVERSE_HOLD_TIME: f32 = 0.6;
const TURN_CREEP: f32 = 40f32.to_radians();
const TURN_LOW: f32 = 120f32.to_radians();
const TURN_HIGH: f32 = 45f32.to_radians();
const ACCEL: f32 = 1400.0;
const COAST_DECEL: f32 = 240.0;
const BRAKE_DECEL: f32 = 1500.0;
const MAX_DT: f32 = 0.05;

// [design] Rigid pitch dynamics (wheelie / stoppie) mass, geometry, and thresholds.
const BIKE_MASS: f32 = 180.0;
const RIDER_MASS: f32 = 80.0;
const TOTAL_MASS: f32 = BIKE_MASS + RIDER_MASS;
const COM_HEIGHT: f32 = 0.62;
const COM_BEHIND_MID: f32 = 0.08;
// Effective combined COM travel and maximum rider moment (N*m) under load.
const RIDER_SHIFT_M: f32 = 0.30;
const WEIGHT_SHIFT_PITCH_TORQUE: f32 = 1500.0;
const WHEELIE_LIFT_WEIGHT_BACK: f32 = 0.5;
const RIDER_HOLD_ANGLE: f32 = 25.0_f32.to_radians();
// [owner-feel] Nose-up squat under gas that is not allowed to lift the front.
const ACCEL_SQUAT: f32 = 2.4_f32.to_radians();
const PITCH_INERTIA_EXTRA: f32 = 40.0;
const DEFAULT_WHEELBASE_M: f32 = 2.0 * AXLE_OFFSET / UNITS_PER_M;
// [owner-feel] Was 0.65: plain full gas out-torqued gravity below ~300 u/s and lifted.
const DRIVE_FORCE_SCALE: f32 = 0.45;
const WHEELIE_TOP_SPEED_FLOOR: f32 = 0.15;
const WHEELIE_LOW_SPEED: f32 = 250.0;
const WHEELIE_FEATHER_THROTTLE: f32 = 0.55;
const WHEELIE_HARD_THROTTLE: f32 = 0.75;
const WHEELIE_LOW_BOOST: f32 = 1.35;
const CLUTCH_POP_WINDOW: f32 = 0.2;
// [owner-feel] Was 1.5; a clutch pop must lift on its own with the lower drive scale.
const CLUTCH_POP_BOOST: f32 = 2.0;
const CLUTCH_POP_DURATION: f32 = 0.35;
const STOPPIE_MIN_SPEED: f32 = 150.0;
const STOPPIE_HARD_BRAKE: f32 = 0.75;
const FRONT_BRAKE_SHARE: f32 = 1.0;
// [owner-feel] Was 8 deg past the weight-shifted balance. Now measured from the neutral
// balance (~47 deg), leaving a 20 deg window to recover with W or the brake.
// [owner-feel 12-17] Was 20 deg: wheelies/stoppies looped out too easily.
const FLIP_MARGIN: f32 = 28.0_f32.to_radians();
const PITCH_UP_THRESHOLD: f32 = 3.0_f32.to_radians();
const PITCH_DAMPING: f32 = 0.8;
const WHEELIE_STEER_SCALE: f32 = 0.4;
const WHEELIE_LEAN_LIMIT: f32 = 15.0_f32.to_radians();
const AIRBORNE_WHEEL_SPIN_DECEL: f32 = 60.0;
const LAND_SOFT_PITCH_RATE: f32 = 3.0;
// [owner-feel 12-17] Was 7 rad/s: front-end slams on bumps threw the rider too often.
const LAND_CRASH_PITCH_RATE: f32 = 11.0;
const LAND_CRASH_LEAN: f32 = 20.0_f32.to_radians();
// [owner-feel] Was 0.30: keep the chase camera close to level in wheelies/stoppies.
const CHASE_PITCH_SHARE: f32 = 0.10;
const CONSOLE_WHEELIE_DEG: f32 = 25.0;
const FLIP_LOOP_BACK: f32 = 180.0;
const FLIP_LOOP_UP: f32 = 200.0;
const FLIP_LOOP_SPIN: f32 = 3.0;
const FLIP_ENDO_FWD: f32 = 220.0;
const FLIP_ENDO_UP: f32 = 220.0;
const FLIP_ENDO_SPIN: f32 = 4.0;

// [design] Airborne trick rotation, gyro trim, damping, and landing tolerances.
const AIR_PITCH_ACCEL: f32 = 12.0;
const AIR_MAX_PITCH_RATE: f32 = 360.0_f32.to_radians();
const AIR_PITCH_DAMPING: f32 = 0.6;
/// [owner-feel 12-17] Arcade forgiveness: with the lean stick released the flip stops quickly
/// instead of carrying its momentum into a crash (damping 1/s).
const AIR_PITCH_RELEASE_DAMPING: f32 = 5.0;
/// Lean stick below this counts as released for `AIR_PITCH_RELEASE_DAMPING`.
const AIR_PITCH_RELEASE_DEADZONE: f32 = 0.15;
const AIR_GYRO_GAS_ACCEL: f32 = 2.2;
const AIR_GYRO_BRAKE_ACCEL: f32 = 2.6;
const AIR_YAW_ACCEL: f32 = 5.0;
const AIR_MAX_YAW_RATE: f32 = 180.0_f32.to_radians();
const AIR_YAW_DAMPING: f32 = 0.8;
const AIR_ROLL_ACCEL: f32 = 4.5;
const AIR_MAX_ROLL_RATE: f32 = 180.0_f32.to_radians();
const AIR_ROLL_DAMPING: f32 = 0.8;
/// Air steering (roll/yaw) only starts after this long off the ground, so road hops ignore it.
const AIR_CONTROL_DELAY: f32 = 0.45;
/// Gravity multiplier while both wheels are off the ground.
const AIR_GRAVITY_SCALE: f32 = 1.7;
/// Sideways stick below this does nothing in the air.
const AIR_STEER_DEADZONE: f32 = 0.25;
/// Roll damping (1/s) during a brief hop, before air control starts.
const SHORT_HOP_ROLL_DAMPING: f32 = 6.0;
/// Ground snap: if the road just falls away (the drop needs less than this change in
/// vertical speed, game units/s, ~1.7 m/s, and is under `SNAP_MAX_GAP` units) the bike
/// follows it instead of hopping off every terrain facet edge going downhill.
const SNAP_MAX_DV: f32 = 120.0;
const SNAP_MAX_GAP: f32 = 12.0;
/// [design] A mod that soaks up rough ground (`rough_absorption`) also keeps the wheels on a road
/// that falls away, however sharply it breaks downward: only a bike climbing faster than this
/// (units a second, ~5 m/s) takes off at the top. A real edge is a wider gap than the snap.
const STICK_RISE: f32 = 350.0;
// [owner-feel 12-17] Was 25/20 deg: "it is a game, there should be a bit of forgiveness".
const AIR_LAND_MAX_PITCH: f32 = 40.0_f32.to_radians();
const AIR_LAND_MAX_LEAN: f32 = 30.0_f32.to_radians();
const AIR_LAND_MAX_YAW: f32 = 45.0_f32.to_radians();
const AIR_LAND_YAW_MIN_SPEED: f32 = 100.0;
/// Landings softer than this vertical speed (game units/s, ~5.7 m/s: a drop of about 1.5 m,
/// a bump on rough road) are small hops: the rider absorbs them unless the bike lands far off.
const SMALL_HOP_FALL_SPEED: f32 = 400.0;
/// Small-hop tolerances: wider than a real jump's, so road bumps never throw the rider.
const SMALL_HOP_MAX_PITCH: f32 = 65.0_f32.to_radians();
/// A bike hopping a bump mid-corner is leaned for the corner (up to ~45 deg), so allow that.
// [owner-feel 12-17] Was 50: a 50.7 deg lean over a bump threw the owner mid-corner.
const SMALL_HOP_MAX_LEAN: f32 = 60.0_f32.to_radians();
const AIR_POSE_TUCK: f32 = 0.45;
const AIR_POSE_SHIFT_SCALE: f32 = 0.35;
const CHASE_AIR_PITCH_MAX: f32 = 28.0_f32.to_radians();
const CHASE_AIR_PITCH_TAU: f32 = 0.16;
const CHASE_AIR_LEVEL_TAU: f32 = 0.22;
/// [design] The first-person view takes the ground's slope through this ease as well, so a climb
/// tilts it and rolling ground at speed hardly does.
const FP_HILL_TAU: f32 = 0.3;
/// [design] How much of a stoppie's and of a wheelie's tilt the first-person view does not take
/// up. The bars lie 16 degrees under the middle of the view and its edge at 30, so they stay in
/// it, [`FP_AIR_MAX_LAG`] more included. A wheelie has more room, and keeps the road in view.
const FP_TILT_DOWN: f32 = 6.0_f32.to_radians();
const FP_TILT_UP: f32 = 10.0_f32.to_radians();

/// Fallback pillion seat offset behind `rider` marker in bike-local metres (`-X`) when
/// `moto.glb` lacks a `seat_rear` node.
pub const PILLION_BEHIND_M: f32 = 0.28;
/// Fallback pillion seat offset below `rider` marker in bike-local metres (`-Y`) when
/// `moto.glb` lacks a `seat_rear` node.
pub const PILLION_LOWER_M: f32 = 0.04;

/// Compute the motorcycle pillion seat position in Bevy world space from the bike root
/// transform, rider marker world position (Bevy space), and optional `seat_rear` marker
/// world position (Bevy space).
pub fn pillion_world_pos_bevy(
    root_tf: &Transform,
    rider_world_bevy: Vec3,
    seat_rear_world_bevy: Option<Vec3>,
) -> Vec3 {
    if let Some(rear) = seat_rear_world_bevy {
        return rear;
    }
    let scale = root_tf.scale;
    let offset_local = Vec3::new(
        -PILLION_BEHIND_M * scale.x,
        -PILLION_LOWER_M * scale.y,
        0.0,
    );
    rider_world_bevy + root_tf.rotation * offset_local
}

/// Mod-relative GLB path shared by ride telemetry, lights and co-op.
#[derive(Component, Clone, Debug)]
pub struct VehicleAssetName(pub String);

/// How far beside the bike its rider is put down, game units, for a model that names it ([`get_off_side`]).
#[derive(Component, Clone, Copy, Debug)]
pub struct RideGetOff(pub f32);

/// The distance without one [design].
const GET_OFF_SIDE: f32 = 100.0;

/// A bike model's own get-off distance, game units: a node named `get_off:<metres>`, 0.5 to 3 m.
pub fn get_off_side<'a>(mut names: impl Iterator<Item = &'a str>) -> Option<f32> {
    let metres: f32 = names.find_map(|n| n.strip_prefix("get_off:"))?.trim().parse().ok()?;
    (0.5..=3.0).contains(&metres).then_some(metres * 70.0)
}

/// Attached only to mesh-instance roots whose glTF declared a rider marker.
#[derive(Component)]
pub struct RideMesh {
    pub rider: Entity,
    pub seat_rear: Option<Entity>,
    pub steer: Option<Entity>,
    pub grip_l: Option<Entity>,
    pub grip_r: Option<Entity>,
    pub peg_l: Option<Entity>,
    pub peg_r: Option<Entity>,
    pub wheel_f: Option<Entity>,
    pub wheel_r: Option<Entity>,
    /// The name the prompt shows ("Motorcycle" when the glTF names none): from a node
    /// named `display_name:<text>`, so each bike model names itself.
    pub display_name: Option<String>,
    /// The side stand: the glTF's `kickstand` node and its rest (deployed) transform.
    pub stand: Option<(Entity, Transform)>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct RideControls {
    /// Gas in `[0, 1]` from `Control::Use` (Attack: LMB / RT, analog on pad) or forward key fallback.
    gas: f32,
    /// Brake in `[0, 1]` from `Control::Block` (Zoom/aim: RMB / LT, analog on pad) or back key fallback.
    brake: f32,
    /// Steering in `[-1, 1]`, positive turns left (+Z game yaw).
    steer: f32,
    /// Rider weight shift in `[-1, 1]`: `+1` lean forward (W / stick up), `-1` lean back (S / stick down).
    weight_shift: f32,
    /// Rear-wheel handbrake from `Space` (keyboard) or `RB` (`GamepadButton::RightTrigger` on pad).
    handbrake: bool,
}

/// Bike-local surface profile sampled from the bike's `RideMesh` triangles at mount.
/// Coordinates are in bike-local metres: `+X` forward, `+Y` up, `+Z` right, origin at
/// the bike root.
#[derive(Clone, Debug, Default)]
pub struct BikeSurface {
    pub x_min: f32,
    pub x_step: f32,
    pub y_min: f32,
    pub y_step: f32,
    /// Top surface height `y` (metres) along the centreline (`|z| <= CENTRE_HALF_WIDTH`)
    /// per `x` slice (seat + tank).
    pub top_y: Vec<Option<f32>>,
    /// Maximum lateral body half-width (`|z|`, metres) per `x` slice across all `y`.
    pub half_width: Vec<f32>,
    /// Lateral body half-width (`|z|`, metres) per `(x_slice, y_band)` cell (tank, engine).
    pub band_half_width: Vec<[f32; Self::Y_BANDS]>,
}

const MAX_CLIP_POLY: usize = 12;

fn clip_poly(verts: &[Vec3], out: &mut [Vec3; MAX_CLIP_POLY], dist: impl Fn(Vec3) -> f32) -> usize {
    let n = verts.len();
    if n == 0 {
        return 0;
    }
    let mut out_len = 0;
    let mut prev = verts[n - 1];
    let mut prev_d = dist(prev);
    for &curr in verts {
        let curr_d = dist(curr);
        let prev_in = prev_d >= 0.0;
        let curr_in = curr_d >= 0.0;
        if prev_in != curr_in {
            let denom = prev_d - curr_d;
            if denom.abs() > 1e-12 && out_len < MAX_CLIP_POLY {
                let t = (prev_d / denom).clamp(0.0, 1.0);
                out[out_len] = prev.lerp(curr, t);
                out_len += 1;
            }
        }
        if curr_in && out_len < MAX_CLIP_POLY {
            out[out_len] = curr;
            out_len += 1;
        }
        prev = curr;
        prev_d = curr_d;
    }
    out_len
}

fn collect_mesh_triangles(mesh: &Mesh, local_to_bike_m: Affine3A, out: &mut Vec<[Vec3; 3]>) {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return;
    }
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return;
    };
    let xform = |idx: usize| -> Option<Vec3> {
        let p = *positions.get(idx)?;
        let v = local_to_bike_m.transform_point3(Vec3::from_array(p));
        v.is_finite().then_some(v)
    };
    match mesh.indices() {
        Some(Indices::U32(indices)) => {
            for tri in indices.as_chunks::<3>().0 {
                if let (Some(a), Some(b), Some(c)) = (
                    xform(tri[0] as usize),
                    xform(tri[1] as usize),
                    xform(tri[2] as usize),
                ) {
                    out.push([a, b, c]);
                }
            }
        }
        Some(Indices::U16(indices)) => {
            for tri in indices.as_chunks::<3>().0 {
                if let (Some(a), Some(b), Some(c)) = (
                    xform(tri[0] as usize),
                    xform(tri[1] as usize),
                    xform(tri[2] as usize),
                ) {
                    out.push([a, b, c]);
                }
            }
        }
        None => {
            for i in (0..positions.len()).step_by(3) {
                if i + 2 < positions.len() {
                    if let (Some(a), Some(b), Some(c)) = (xform(i), xform(i + 1), xform(i + 2)) {
                        out.push([a, b, c]);
                    }
                }
            }
        }
    }
}

impl BikeSurface {
    pub const Y_BANDS: usize = 16;
    pub const CENTRE_HALF_WIDTH: f32 = 0.12;
    const SLICE_STEP: f32 = 0.02;
    const MAX_SLICES: usize = 256;

    pub fn from_mesh(mesh: &Mesh, local_to_bike_m: Affine3A) -> Option<Self> {
        let mut tris = Vec::new();
        collect_mesh_triangles(mesh, local_to_bike_m, &mut tris);
        Self::from_triangles(&tris)
    }

    pub fn from_triangles(triangles: &[[Vec3; 3]]) -> Option<Self> {
        let mut x_min = f32::INFINITY;
        let mut x_max = f32::NEG_INFINITY;
        let mut y_min = f32::INFINITY;
        let mut y_max = f32::NEG_INFINITY;
        for tri in triangles {
            if !tri.iter().all(|v| v.is_finite()) {
                continue;
            }
            for v in tri {
                x_min = x_min.min(v.x);
                x_max = x_max.max(v.x);
                y_min = y_min.min(v.y);
                y_max = y_max.max(v.y);
            }
        }
        if !x_min.is_finite() || !x_max.is_finite() || !y_min.is_finite() || !y_max.is_finite() {
            return None;
        }
        let x_span = (x_max - x_min).max(Self::SLICE_STEP);
        let count = ((x_span / Self::SLICE_STEP).ceil() as usize).clamp(1, Self::MAX_SLICES);
        let x_step = x_span / count as f32;
        let y_span = (y_max - y_min).max(Self::SLICE_STEP);
        let y_step = y_span / Self::Y_BANDS as f32;

        let mut top_y = vec![None::<f32>; count];
        let mut half_width = vec![0.0_f32; count];
        let mut band_half_width = vec![[0.0_f32; Self::Y_BANDS]; count];

        for tri in triangles {
            if !tri.iter().all(|v| v.is_finite()) {
                continue;
            }
            let tx_min = tri[0].x.min(tri[1].x).min(tri[2].x);
            let tx_max = tri[0].x.max(tri[1].x).max(tri[2].x);
            let i0 = (((tx_min - x_min) / x_step).floor() as isize)
                .clamp(0, (count - 1) as isize) as usize;
            let i1 = (((tx_max - x_min) / x_step).floor() as isize)
                .clamp(0, (count - 1) as isize) as usize;

            for i in i0..=i1 {
                let sx0 = x_min + i as f32 * x_step - 1e-5;
                let sx1 = x_min + (i + 1) as f32 * x_step + 1e-5;
                let mut buf_a = [Vec3::ZERO; MAX_CLIP_POLY];
                let mut buf_b = [Vec3::ZERO; MAX_CLIP_POLY];
                let n = clip_poly(tri, &mut buf_a, |p| p.x - sx0);
                let n = clip_poly(&buf_a[..n], &mut buf_b, |p| sx1 - p.x);
                if n == 0 {
                    continue;
                }
                let slice_poly = &buf_b[..n];

                let mut py_min = f32::INFINITY;
                let mut py_max = f32::NEG_INFINITY;
                for &p in slice_poly {
                    half_width[i] = half_width[i].max(p.z.abs());
                    py_min = py_min.min(p.y);
                    py_max = py_max.max(p.y);
                }

                let j0 = (((py_min - y_min) / y_step).floor() as isize)
                    .clamp(0, (Self::Y_BANDS - 1) as isize) as usize;
                let j1 = (((py_max - y_min) / y_step).floor() as isize)
                    .clamp(0, (Self::Y_BANDS - 1) as isize) as usize;
                let mut ybuf_a = [Vec3::ZERO; MAX_CLIP_POLY];
                let mut ybuf_b = [Vec3::ZERO; MAX_CLIP_POLY];
                for (j, band) in band_half_width[i].iter_mut().enumerate().take(j1 + 1).skip(j0) {
                    let by0 = y_min + j as f32 * y_step - 1e-5;
                    let by1 = y_min + (j + 1) as f32 * y_step + 1e-5;
                    let yn = clip_poly(slice_poly, &mut ybuf_a, |p| p.y - by0);
                    let yn = clip_poly(&ybuf_a[..yn], &mut ybuf_b, |p| by1 - p.y);
                    for &p in &ybuf_b[..yn] {
                        *band = band.max(p.z.abs());
                    }
                }

                let cn = clip_poly(slice_poly, &mut ybuf_a, |p| p.z + Self::CENTRE_HALF_WIDTH);
                let cn = clip_poly(&ybuf_a[..cn], &mut ybuf_b, |p| {
                    Self::CENTRE_HALF_WIDTH - p.z
                });
                if cn > 0 {
                    let mut max_y = f32::NEG_INFINITY;
                    for &p in &ybuf_b[..cn] {
                        max_y = max_y.max(p.y);
                    }
                    top_y[i] = Some(top_y[i].map_or(max_y, |cur| cur.max(max_y)));
                }
            }
        }

        Some(Self {
            x_min,
            x_step,
            y_min,
            y_step,
            top_y,
            half_width,
            band_half_width,
        })
    }

    pub fn x_max(&self) -> f32 {
        self.x_min + self.top_y.len() as f32 * self.x_step
    }

    /// Top surface height `y` (metres) along the centreline at bike-local `x`.
    pub fn top_y(&self, x: f32) -> Option<f32> {
        let n = self.top_y.len();
        if n == 0 || !x.is_finite() || x < self.x_min || x > self.x_max() {
            return None;
        }
        let f = (x - (self.x_min + 0.5 * self.x_step)) / self.x_step;
        if f <= 0.0 {
            return self.top_y[0];
        }
        if f >= (n - 1) as f32 {
            return self.top_y[n - 1];
        }
        let i = f.floor() as usize;
        let t = f - i as f32;
        match (self.top_y[i], self.top_y[i + 1]) {
            (Some(a), Some(b)) => Some(a + (b - a) * t),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Maximum lateral body half-width (`|z|`, metres) at bike-local `x`.
    pub fn half_width(&self, x: f32) -> f32 {
        let n = self.half_width.len();
        if n == 0 || !x.is_finite() || x < self.x_min || x > self.x_max() {
            return 0.0;
        }
        let f = (x - (self.x_min + 0.5 * self.x_step)) / self.x_step;
        if f <= 0.0 {
            return self.half_width[0];
        }
        if f >= (n - 1) as f32 {
            return self.half_width[n - 1];
        }
        let i = f.floor() as usize;
        let t = f - i as f32;
        self.half_width[i] + (self.half_width[i + 1] - self.half_width[i]) * t
    }

    /// Lateral body half-width (`|z|`, metres) at bike-local `x` within vertical band
    /// `[y - y_margin, y + y_margin]`. Returns `0.0` outside the bike's `x` or `y` extent.
    pub fn half_width_at(&self, x: f32, y: f32, y_margin: f32) -> f32 {
        let n = self.band_half_width.len();
        if n == 0 || !x.is_finite() || !y.is_finite() || x < self.x_min || x > self.x_max() {
            return 0.0;
        }
        let y_max = self.y_min + Self::Y_BANDS as f32 * self.y_step;
        let lo_y = y - y_margin.max(0.0);
        let hi_y = y + y_margin.max(0.0);
        if hi_y < self.y_min || lo_y > y_max {
            return 0.0;
        }
        let j0 = (((lo_y - self.y_min) / self.y_step).floor() as isize)
            .clamp(0, (Self::Y_BANDS - 1) as isize) as usize;
        let j1 = (((hi_y - self.y_min) / self.y_step).floor() as isize)
            .clamp(0, (Self::Y_BANDS - 1) as isize) as usize;
        let slice_hw = |i: usize| -> f32 {
            self.band_half_width[i][j0..=j1].iter().fold(0.0_f32, |m, &w| m.max(w))
        };
        let f = (x - (self.x_min + 0.5 * self.x_step)) / self.x_step;
        if f <= 0.0 {
            return slice_hw(0);
        }
        if f >= (n - 1) as f32 {
            return slice_hw(n - 1);
        }
        let i = f.floor() as usize;
        let t = f - i as f32;
        let a = slice_hw(i);
        let b = slice_hw(i + 1);
        a + (b - a) * t
    }
}

/// What `SetRideRider` asked of the rider's pose in a turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiderStyle {
    /// The torso's roll into the turn at full lean, radians.
    pub roll: f32,
    /// How far the hips move to the inside at full lean, game units.
    pub hips: f32,
    /// The share of the bike's bank the head is held level against.
    pub level: f32,
}

/// How a hand holds its grip. The default is a fist round it, the palm as the engine has it.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct GripHold {
    /// How far the palm has turned with the grip, in the axes of [`RidePose::bike_frame`].
    pub turn: Quat,
    /// 0, fingers closed, to 1, straight.
    pub open: f32,
}

/// Current game-space targets for the renderer. Absent outside a ride.
#[derive(Clone, Copy, Default, Debug)]
pub struct RidePose {
    /// A car's seat: its driver sits back against it, not forward over a tank.
    pub car: bool,
    pub seconds: f32,
    pub speed_fraction: f32,
    pub throttle: f32,
    pub brake: f32,
    pub bike_origin: Vec3,
    pub rider: Vec3,
    pub eye: Vec3,
    pub heading: f32,
    pub lean: f32,
    pub bike_frame: Quat,
    /// Signed turn effort, positive toward bike right. Excludes rest bank.
    pub hang_off: f32,
    /// A mod's own rider pose; none is the engine's.
    pub style: Option<RiderStyle>,
    /// Signed rider weight shift in `[-1, 1]`: positive leans forward (tucks), negative leans back.
    pub weight_shift: f32,
    pub pitch: f32,
    pub left_ground: Option<(Vec3, f32)>,
    pub grips: [Option<Vec3>; 2],
    /// How each hand holds its grip.
    pub hands: [GripHold; 2],
    pub pegs: [Option<Vec3>; 2],
    /// Added torso lean in radians: `x` toward the right, `y` forward ([`SeatSway`]).
    pub sway: Vec2,
}

/// The give of a body in a car seat: forward under braking, a little back under
/// acceleration, outward in a turn. Both what is read from the car and the lean are
/// eased, so neither a bump nor a frame of any length shakes the body.
#[derive(Clone, Copy, Debug, Default)]
pub struct SeatSway {
    velocity: [Ease; 2],
    lean: [Ease; 2],
    started: bool,
}

// [design] Seconds to settle, the pull (in g) at which the lean is full, and the lean.
const SWAY_READ_SETTLE: f32 = 0.25;
const SWAY_SETTLE: f32 = 0.4;
const SWAY_BRAKE_G: f32 = 0.6;
const SWAY_TURN_G: f32 = 0.8;
const SWAY_FORWARD: f32 = 7.0_f32.to_radians();
const SWAY_SIDE: f32 = 5.0_f32.to_radians();

impl SeatSway {
    /// `velocity` is how the car is drawn moving (game units a second) and `frame` its
    /// body; returns [`RidePose::sway`].
    pub fn step(&mut self, velocity: Vec3, frame: Quat, dt: f32) -> Vec2 {
        if !std::mem::replace(&mut self.started, true) {
            // Boarding a moving car is not being thrown about.
            self.velocity = [Ease { x: velocity.x, v: 0.0 }, Ease { x: velocity.y, v: 0.0 }];
        }
        self.velocity[0].step(velocity.x, SWAY_READ_SETTLE, dt);
        self.velocity[1].step(velocity.y, SWAY_READ_SETTLE, dt);
        let pull = frame.inverse() * Vec3::new(self.velocity[0].v, self.velocity[1].v, 0.0);
        let gravity = 9.81 * 70.0;
        let side = -(pull.x / (SWAY_TURN_G * gravity)).clamp(-1.0, 1.0) * SWAY_SIDE;
        let forward = (-pull.y / (SWAY_BRAKE_G * gravity)).clamp(-0.5, 1.0) * SWAY_FORWARD;
        Vec2::new(self.lean[0].step(side, SWAY_SETTLE, dt), self.lean[1].step(forward, SWAY_SETTLE, dt))
    }
}

/// One-shot launch kinematics for the player's knockdown ragdoll after a bike crash.
#[derive(Clone, Copy, Debug)]
pub struct RideCrash {
    pub pose: RidePose,
    pub root: Entity,
    pub pivot: [f32; 3],
    pub angvel: [f32; 3],
    /// Physics reference or vehicle ID of the chassis to spawn clear of.
    pub chassis: Option<u32>,
    /// Unit forward/up direction (game space) for initial overlap push-out.
    pub push_dir: [f32; 3],
    /// Unit horizontal throw direction (game XY) for the crash follow camera.
    pub throw_dir: [f32; 2],
}

#[derive(Default)]
struct Look {
    offset: Vec2,
    idle: f32,
}

// [design] Rest below the horizon to include the cockpit.
const REST_PITCH: f32 = -12f32.to_radians();

impl Look {
    fn update(&mut self, heading: f32, delta: Vec2, dt: f32) -> (f32, f32) {
        if delta != Vec2::ZERO {
            self.idle = 0.0;
            self.offset = (self.offset + delta).clamp(
                Vec2::new(-100f32.to_radians(), -60f32.to_radians() - REST_PITCH),
                Vec2::new(100f32.to_radians(), 45f32.to_radians() - REST_PITCH),
            );
        } else {
            self.idle += dt;
            if self.idle > 1.5 {
                self.offset *= (-5.0 * dt.min(self.idle - 1.5)).exp();
            }
        }
        (heading + self.offset.x, REST_PITCH + self.offset.y)
    }
}

#[derive(Debug)]
enum Sweep {
    Steep,
    Idle,
    Error,
    Clear(f32),
    Hit(f32, f32, WallHit),
    /// Clear of walls, through a loose thing worth feeling: travel, speed it took, its mass.
    Loose(f32, f32, f32, WallHit),
}

/// What stands in a ride's way.
#[derive(Clone, Copy, Debug)]
struct WallHit {
    /// `None` for a mod's rig that is solid for the world.
    owner: Option<fnv_phys::Owner>,
    fraction: f32,
    point: [f32; 3],
    normal: [f32; 3],
}

impl WallHit {
    /// A placed thing or a mod's rig, no ground and nobody: hitting it can throw a rider whose
    /// crash limits a mod set.
    fn throws(&self) -> bool {
        matches!(self.owner, None | Some(fnv_phys::Owner::Ref { .. }))
    }
}

/// The first wall on the way, a mod's rig too unless `rigs` lets it through.
fn sweep_ride_walls(
    queries: &fnv_phys::Queries,
    shape: &fnv_collide::Shape,
    at: &fnv_collide::Iso,
    motion: Vec3,
    (filter, rigs): (&fnv_phys::Filter, RigFilter),
    walkable: f32,
) -> Result<Option<WallHit>, fnv_phys::ConvertError> {
    let motion = motion.to_array();
    let wall = queries.sweep_walls(shape, at, motion, filter, walkable)?
        .map(|h| WallHit { owner: Some(h.owner), fraction: h.fraction, point: h.point, normal: h.normal });
    let rig = queries.sweep_rig_walls(shape, at, motion, rigs, walkable)?
        .map(|h| WallHit { owner: None, fraction: h.fraction, point: h.point, normal: h.normal });
    Ok(match (wall, rig) {
        (Some(wall), Some(rig)) => Some(if rig.fraction < wall.fraction { rig } else { wall }),
        (wall, rig) => wall.or(rig),
    })
}

impl Sweep {
    fn wobble(&self, w: &mut Wobble, loss: f32, limits: [f32; 2], yaw: f32, dt: f32) {
        if limits[0] <= 0.0 {
            return;
        }
        match self {
            Self::Hit(_, _, hit) => w.hit(loss, limits, toward_left(hit.normal, yaw)),
            Self::Loose(_, _, mass, hit) => {
                let loss = if *mass >= LOOSE_THROWS { loss } else { 0.0 };
                w.hit(loss, limits, toward_left(hit.normal, yaw));
            }
            Self::Clear(_) => w.clear_road(dt),
            _ => {}
        }
    }
}

struct Mount {
    /// Yaw, lean and pitch before the last physics step, and what this frame draws between
    /// that step's two ends.
    before_step: Option<(f32, f32, f32)>,
    draw_alpha: Option<f32>,
    draw_lean: Option<f32>,
    /// Just got on: the lean still coming over from the stand's.
    stand: Option<Settle>,
    draw_shift: Vec3,
    view_bridge: Option<crate::codemod_p2d::Phase2dBridge>,
    bank: Bank,
    slip: f32,
    slide: Slide,
    burnout: Burnout,
    throttle_cut: f32,
    /// What it last ran into: its owner, none for a mod's rig.
    contact: Option<Option<fnv_phys::Owner>>,
    sweep: Sweep,
    stop: Stop,
    pose: RidePose,
    ease: PoseEase,
    surface: Option<BikeSurface>,
    motion: CameraMotion,
    look: Look,
    chase: Option<Chase>,
    steering: Option<(Entity, Quat)>,
    angle: f32,
    bar_angle: f32,
    bar_rate: f32,
    wheels: [Option<(Entity, Transform)>; 2],
    suspension: Suspension,
    assist: DriveAssist,
    flight_yaw: Option<f32>,
    air_start_pitch: f32,
    air_flips: u32,
    /// Seconds the bike has been off the ground in the current hop.
    air_elapsed: f32,
    air_yaw_rate: f32,
    fp_air_pitch: f32,
    /// The slope the first-person view lies along.
    fp_hill: f32,
    /// How far a stoppie or a wheelie tips that view off the hill, up positive, and how far this
    /// may trail the bike just now.
    fp_tip: f32,
    fp_tip_limit: f32,
    /// How far that view may trail the bike just now; zero on the ground.
    fp_air_limit: f32,
    /// The bike's drawn pitch at the last first-person picture of a flight, and the view since it ended.
    fp_flown: Option<f32>,
    fp_landing: Option<Landing>,
    /// The damping taken off after a hard landing, and the seconds that still holds.
    bounce: f32,
    bounce_left: f32,
    /// The bike's and the rider's give after a landing, and the rider's past the bike's before the last step.
    give: [[f32; 2]; 2],
    give_before: f32,
    wobble: Wobble,
    contacts: [fnv_codemod::phase2d::RideWheel; 2],
    wheel_spin: [f32; 2],
    wheel_speed: [f32; 2],
    stunt_log_timer: f32,
    yaw_rate: f32,
    pitch_rate: f32,
    previous_pitch: f32,
    /// The chase camera ran since the last first-person tick, so `player.pitch` is not the ride's yet.
    look_stale: bool,
    previous_weapon: bool,
    root: Entity,
    previous_view: Pov,
    controls: RideControls,
    speed: f32,
    pos: Vec3,
    yaw: f32,
}

struct DownedBike {
    pos: Vec3,
    yaw: f32,
    speed: f32,
    slip: f32,
    start_lean: f32,
    target_lean: f32,
    tip_elapsed: f32,
    suspension: Suspension,
    spin: f32,
    wheel_speed: f32,
    wheels: [Option<(Entity, Transform)>; 2],
    steering: Option<(Entity, Quat)>,
}

const CRASH_LOG_WINDOW: f32 = 1.0;
const CRASH_LOG_INTERVAL: f32 = 0.1;

struct CrashMonitor {
    chassis_id: u32,
    elapsed: f32,
    since_log: f32,
    logged_first: bool,
    window_min: f32,
}

impl CrashMonitor {
    fn new(chassis_id: u32) -> Self {
        Self {
            chassis_id,
            elapsed: 0.0,
            since_log: 0.0,
            logged_first: false,
            window_min: f32::INFINITY,
        }
    }
}

#[derive(Component)]
pub struct RideOwner(pub fnv_codemod::modifiers::OwnerScope);

/// [design] Optional model data for a remote driver. The local script owns its
/// own SetRideHandling calls. Those calls contain neither a target nor the
/// other steering mode, so a host cannot infer this table from them.
#[derive(Component, Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteHandling {
    accel: f32,
    both: [f32; 2],
    single: [f32; 2],
    pitch_rad: f32,
    delay_s: f32,
}

impl RemoteHandling {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let model: Self = serde_json::from_slice(bytes).ok()?;
        let valid = |[g, speed]: [f32; 2]| (0.0..=3.0).contains(&g) && (0.0..=5000.0).contains(&speed);
        ((0.0..=1.5).contains(&model.accel) && valid(model.both) && valid(model.single)
            && (0.0..=std::f32::consts::PI).contains(&model.pitch_rad)
            && (0.0..=5.0).contains(&model.delay_s)).then_some(model)
    }
}

#[derive(Default)]
struct WheelMode {
    single: Option<bool>,
    elapsed: f32,
}

impl WheelMode {
    fn resolve(&mut self, base: RideHandling, model: Option<&RemoteHandling>, bike: &Suspension, dt: f32) -> RideHandling {
        let Some(model) = model else {
            *self = default();
            return base;
        };
        let [front, rear] = bike.comp.map(|c| c > 0.0);
        let want = !bike.airborne() && bike.pitch.abs() > model.pitch_rad && front != rear;
        let single = self.single.get_or_insert(want);
        if *single == want {
            self.elapsed = 0.0;
        } else {
            self.elapsed += dt;
            if self.elapsed >= model.delay_s {
                *single = want;
                self.elapsed = 0.0;
            }
        }
        let [turn_g, turn_speed] = if *single { model.single } else { model.both };
        RideHandling { accel: model.accel, turn_g, turn_speed, ..base }
    }
}

// Allow the guest's full loading budget plus the fade and a network round trip.
const GATE_DRIVER_TIMEOUT: f32 = crate::loading::TIMEOUT_SECS as f32 + 5.0;

struct GateWait {
    driver: (u8, u32),
    door: u32,
    world: u32,
    elapsed: f32,
    ready: bool,
}

#[derive(Default)]
struct RemoteBike {
    generation: u32,
    waiting_for_road: bool,
    actor: u32,
    /// Handle of this ride while the host's seat table confirms this live guest.
    pillion_token: Option<u64>,
    gate_driver: Option<(u8, u32, u64)>,
    gate_wait: Option<GateWait>,
    controls: RideControls,
    /// How far the rider leans forward (1) or back (-1).
    weight: f32,
    assist: DriveAssist,
    age: f32,
    speed: f32,
    steering: f32,
    bar_angle: f32,
    bar_rate: f32,
    slip: f32,
    /// Skid of the front and rear wheel, 0 to 1.
    skid: [f32; 2],
    /// The way it flies, while both wheels are off the ground.
    flight_yaw: Option<f32>,
    /// Seeded once from the parked bike. A flip can reverse the drawn forward vector.
    yaw: Option<f32>,
    /// Only remove wobble while waiting for road if this is still the pose we wrote.
    last_rotation: Option<Quat>,
    burnout: Burnout,
    mode: WheelMode,
    slide: Slide,
    bank: Bank,
    stop: Stop,
    /// The lean it is drawn at, radians.
    lean: f32,
    wobble: Wobble,
    /// Just got on: the lean still coming over from the stand's.
    stand: Option<Settle>,
    /// The bars' node and its turn at rest.
    bars: Option<(Entity, Quat)>,
    /// The wheels' nodes and where they are at rest, how fast they roll (game units a second)
    /// and how far they have turned.
    wheels: [Option<(Entity, Transform)>; 2],
    wheel_speed: [f32; 2],
    spin: [f32; 2],
}

// [design] Draw and send the same turn within the existing steering range.
fn bars_with_wobble(angle: f32, wobble: Wobble) -> f32 {
    let shake = wobble.bars();
    if shake == 0.0 { angle } else { (angle + shake).clamp(-BARS_MOST, BARS_MOST) }
}

impl RemoteBike {
    /// Roll the wheels with the bike: one off the ground keeps the speed it left with, and the
    /// handbrake locks the rear one.
    fn roll(&mut self, comp: [f32; 2], locked: bool, dt: f32) {
        for (i, comp) in comp.into_iter().enumerate() {
            if i == 1 && locked {
                self.wheel_speed[i] = 0.0;
            } else if comp > 0.0 {
                self.wheel_speed[i] = self.speed;
            }
            self.spin[i] = wheel_angle(self.spin[i], self.wheel_speed[i] * dt);
        }
    }

    /// The ground step already integrated the bank. Only blend the stand and foot here.
    fn finish_lean(&mut self, foot: Option<Vec3>, dt: f32) {
        self.stop.step(foot, dt);
        self.lean = self.bank.angle + (REST_BANK - self.bank.angle) * self.stop.blend();
        if let Some(settle) = &mut self.stand {
            let k = settle.step(dt);
            self.lean = settle.from + (self.lean - settle.from) * k;
            if k >= 1.0 {
                self.stand = None;
            }
        }
    }

    /// Leave the bike as it is, to go over onto its stand from there.
    fn park(self, parked: &mut Suspension) {
        parked.stand_lean = self.lean;
        parked.settle = Some(Settle::new(self.lean));
        parked.bars = self.bars.map(|(node, rest)| (node, rest * Quat::from_rotation_y(self.steering), rest));
        parked.wheels = std::array::from_fn(|i| {
            self.wheels[i].map(|(node, rest)| (node, wheel_pose(rest, self.spin[i], 0.0, 1.0)))
        });
    }
}

/// Somebody thrown off a bike this game moves: another player who drove it, or whoever sat behind
/// the driver, the local player too. Not the local player at the bars, who has [`RideCrash`].
#[derive(Clone, Copy, Debug)]
pub struct ThrownGuest {
    pub root: Entity,
    pub actor: u32,
    /// Game units a second, then radians a second about the world's axes.
    pub velocity: [f32; 3],
    pub spin: [f32; 3],
    /// The level part of the way they are put clear of the bike; the rest of it is upwards.
    pub out: [f32; 2],
}

/// [design] The seat over a bike's root, game units, for the throw of a rider this game does not
/// pose itself.
const SEAT_OVER_ROOT: f32 = 45.0;

/// What a step did to a bike the host moves for another player, for [`guest_crash`].
struct GuestStep {
    outcome: PitchStepOutcome,
    /// It came down in this step: how, and how fast.
    landed: Option<(AirLanding, f32)>,
    /// Speed into a wall, the speed it came at, and the mass if it was a loose thing.
    struck: (f32, f32, Option<f32>),
    /// The speed it had.
    speed: f32,
}

/// Whether that step threw the rider, by the rules for the own bike (`drive`): how, and the speed
/// it cost.
fn guest_crash(bike: &Suspension, lean: f32, limits: Option<CrashTolerance>, step: &GuestStep) -> Option<(CrashKind, f32)> {
    let handling = bike.handling;
    let least = |lost: f32| lost.max(CRASH_IMPACT_SPEED);
    let flip = match limits {
        _ if handling.fall > 0.0 => {
            let lift = bike.rel_pitch();
            let over = lift.abs().max(lean.abs()) >= handling.fall;
            (over && step.landed.is_none() && !bike.airborne())
                .then_some(if lift < 0.0 { FlipKind::Stoppie } else { FlipKind::Wheelie })
        }
        Some(t) => tuned_flip(bike.pitch, lean, t),
        None => step.outcome.flip.filter(|_| step.landed.is_none()),
    };
    if let Some(kind) = flip {
        return Some((CrashKind::Flip(kind), least(step.speed)));
    }
    if let Some((landing, fall)) = &step.landed {
        if landing_crash(landing, *fall, &handling, limits) {
            return Some((CrashKind::Impact, least(step.speed.max(*fall))));
        }
    }
    if limits.is_none() && step.outcome.landing_crash {
        return Some((CrashKind::Impact, least(step.speed.max(step.outcome.landing_rate * bike.half_wheelbase_u()))));
    }
    let (normal, incoming, loose) = step.struck;
    let struck = if loose.is_some_and(|mass| mass < LOOSE_THROWS) { 0.0 } else { normal };
    match limits {
        Some(t) if loose.is_some() => (struck > 0.0 && struck >= t.min_impact_speed).then_some(struck),
        Some(t) => tuned_impact(struck, incoming, t),
        None => crash_trigger(struck, 0.0),
    }
    .map(|lost| (CrashKind::Impact, lost))
}

/// [design] The host follows one particular driver's reservation, even if the
/// same guest gets straight back on. A replacement mesh is a different ride.
struct HostPillion {
    root: Entity,
    token: HandleToken,
    driver_generation: u32,
    markers: (Entity, Option<Entity>),
    chase: Chase,
    /// The bike threw them off, and [`RideToggle::take_thrown_guests`] says so: they stay as
    /// they sat until the fall starts.
    thrown: bool,
}

#[derive(Resource, Default)]
pub struct RideToggle {
    /// Riders thrown off bikes since [`RideToggle::take_thrown_guests`].
    thrown_guests: Vec<ThrownGuest>,
    /// Wheelbases of the bikes that lie where they fell, for whoever stands one up.
    lying: std::collections::HashMap<Entity, f32>,
    /// What `SetRideLean` and `SetRideRebound` last asked for.
    lean_limits: LeanLimits,
    handling: RideHandling,
    landing_rebound: f32,
    /// What `SetRideWobble` asked: the hit that starts a wobble and the one that counts full;
    /// zero is off.
    wobble_limits: [f32; 2],
    rider_style: Option<RiderStyle>,
    remote_bikes: std::collections::HashMap<Entity, RemoteBike>,
    /// The bike whose prompt the player on foot has this frame ([`activate`]).
    aimed: Option<Entity>,
    /// Co-op guest: who drives the bikes, by the host's word.
    drivers_elsewhere: std::collections::HashMap<Entity, u32>,
    /// Co-op guest: the bikes the host says somebody drives.
    stand_up_elsewhere: std::collections::HashSet<Entity>,
    /// Co-op guest: the bikes that lie on the ground by the host's pose, and whether somebody
    /// is standing them up.
    lying_elsewhere: std::collections::HashMap<Entity, bool>,
    guest_controls: RideControls,
    guest_driver_speed: Option<f32>,
    /// The wheels of the bike a co-op guest sits on, front first.
    guest_wheels: [fnv_codemod::phase2d::RideWheel; 2],
    guest_airborne: bool,
    /// How fast the bike a co-op guest sits on falls while it is in the air, for its own mod:
    /// now, and at most in this flight. The host's pose of it carries no such speed.
    guest_fall: Option<(f32, f32)>,
    /// The height that bike was last drawn at.
    guest_height: Option<f32>,
    /// How fast the bike the local player is on came down at its last touchdown, units a second:
    /// 0 in the air (`GetRideLandingSpeed`).
    landing_fall: f32,
    next_generation: u32,
    driver_generation: u32,
    passenger_generations: std::collections::HashMap<Entity, u32>,
    fov: Option<(f32, f32)>,
    enabled: bool,
    explicitly_disabled: bool,
    parked: std::collections::HashMap<Entity, Suspension>,
    speed_limit: Option<f32>,
    orbit: Option<(f32, f32)>, // radians, game units
    chassis: std::collections::HashMap<Entity, u32>,
    mounted: Option<Mount>,
    downed: std::collections::HashMap<Entity, DownedBike>,
    pending_crash: Option<RideCrash>,
    crash_monitor: Option<CrashMonitor>,
    /// Bike root -> seated actor, including PLAYER_REF for the host on the back.
    pillion: std::collections::HashMap<Entity, u32>,
    /// True while this client is a co-op guest (Activating a bike requests pillion seat on host).
    coop_guest: bool,
    /// The driver asked to get off while it rolled: it brakes to a stop first.
    leaving: bool,
    /// Pending co-op guest bike activate toggle (root entity) captured by `activate()`.
    guest_bike_toggle: Option<Entity>,
    host_pillion: Option<HostPillion>,
    /// Local rear seat, or the shared pose path for a guest at the bars.
    local_pillion: Option<Entity>,
    guest_foot: GuestFoot,
    /// The same for the other players' bodies, by the bike each drives.
    driver_feet: std::collections::HashMap<Entity, GuestFoot>,
    /// Who drives the bike the player sits behind, as an actor on this screen.
    pillion_driver: Option<u32>,
    /// Seated pose when the local player is riding as a pillion passenger.
    local_pillion_pose: Option<RidePose>,
}

// [design] Vertical field of view, fraction of bank, peak angular shake.
// [owner-feel] Calmer chase camera: was 4 deg FOV, 0.20 roll, 0.055 deg shake, 1.6 deg kick.
const FOV_GAIN: f32 = 1.5_f32.to_radians();
const ROLL_SHARE: f32 = 0.0;
const SHAKE: f32 = 0.015_f32.to_radians();
const LAND_KICK: f32 = 0.6_f32.to_radians();
// [owner-feel] Chase yaw trail time constant (was 0.15 s): less lateral swing in turns.
const CHASE_YAW_TAU: f32 = 0.06;
const LAND_SPEED: f32 = 420.0;

#[derive(Default)]
struct CameraMotion {
    phase: f32,
    kick: f32,
    age: f32,
}

impl CameraMotion {
    fn land(&mut self, vz: f32) {
        self.kick = LAND_KICK * (-vz / LAND_SPEED).clamp(0.0, 1.0);
        self.age = 0.0;
    }

    fn pitch(&mut self, speed: f32, dt: f32) -> f32 {
        self.phase = (self.phase + dt * 8.0 * std::f32::consts::TAU) % std::f32::consts::TAU;
        self.age += dt;
        SHAKE * speed * speed * self.phase.sin()
            - self.kick * (-8.0 * self.age).exp() * (22.0 * self.age).sin()
    }
}

#[derive(Default)]
struct Chase {
    yaw: f32,
    pull_in: f32,
    swing: f32,
    lift: f32,
    air_pitch: f32,
    air_blend: f32,
}

// [design] 70 game units/m. Keep the lens clear of the seated rider.
const MIN_ARM: f32 = 98.0;
const MAX_LIFT: f32 = 105.0;
const ORBIT_STEP: f32 = 15_f32.to_radians();

/// The rider's eye with the bike's lean taken out: as far from the contact line, but straight up from it. A follow
/// camera held to this stays behind the bike while it leans, instead of sliding into the turn and down with the head.
fn upright_eye(base: Vec3, eye: Vec3, yaw: f32) -> Vec3 {
    let forward = Quat::from_rotation_z(yaw) * Vec3::X;
    let out = eye - base;
    let along = out.dot(forward);
    base + forward * along + Vec3::Z * (out - forward * along).length()
}

struct CameraOrbit {
    at: Vec3,
    center: Vec3,
    yaw: f32,
    offset: f32,
    distance: f32,
}

impl CameraOrbit {
    fn aim(&self, eye: Vec3, t: &mut Transform) {
        t.translation = space::to_bevy(eye.to_array());
        t.look_at(space::to_bevy(self.at.to_array()), Vec3::Y);
    }
}

impl Chase {
    fn clip_camera(
        &mut self,
        phys: &mut PhysState,
        bike: Option<u32>,
        orbit: &CameraOrbit,
        dt: f32,
    ) -> Vec3 {
        // Match control's third-person filter and PhysState::ray's player exclusion.
        let mut filter = fnv_phys::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..default()
        };
        filter.exclude.extend(bike.map(fnv_phys::Key::Ref));
        if let Some(c) = &phys.player {
            filter.exclude.push(c.key());
        }
        let at = orbit.at;
        let from = fnv_collide::Iso {
            translation: at.to_array(),
            ..fnv_collide::Iso::IDENTITY
        };
        // Enclose the rotated chassis in a sphere plus the lens radius. Beyond
        // the far intersection every point on this arm is safe for pull-in.
        let radius = Vec3::from_array(HALF).length() + 10.0;
        let delta = orbit.center - at;
        let mut probe = |swing: f32, lift: f32| {
            let yaw = orbit.yaw + orbit.offset + swing;
            let arm =
                Vec3::Z * (77.0 + lift) - Quat::from_rotation_z(yaw) * Vec3::X * orbit.distance;
            let dir = arm.normalize();
            let along = delta.dot(dir);
            let disc = radius * radius - delta.length_squared() + along * along;
            let floor = if disc >= 0.0 {
                MIN_ARM.max(along + disc.sqrt())
            } else {
                MIN_ARM
            };
            let len = arm.length().max(floor);
            let clear = match phys.world.queries_no_hitvol().sweep(
                &fnv_collide::Shape::Sphere { radius: 10.0 },
                &from,
                (dir * len).to_array(),
                &filter,
            ) {
                Ok(Some(hit)) => len * hit.fraction - 2.0,
                Ok(None) => len,
                Err(_) => return None,
            };
            (clear >= floor).then_some((dir, len, floor, clear))
        };

        // Prefer the requested azimuth, then search both ways, rearward first
        // on ties. Try the lower arm too in case there is an overhang.
        let rear = -orbit.offset.sin().signum();
        let mut choice = None;
        'search: for step in 0..=12 {
            for sign in [rear, -rear] {
                let swing = sign * step as f32 * ORBIT_STEP;
                for lift in [0.0, MAX_LIFT * 0.5, MAX_LIFT] {
                    if let Some(sample) = probe(swing, lift) {
                        choice = Some((swing, lift, sample));
                        break 'search;
                    }
                }
                if step == 0 || step == 12 {
                    break;
                }
            }
        }
        let Some((swing, lift, safe)) = choice else {
            // Fully enclosed or overlapping at the pivot. Preserve framing
            // and self-clearance even when no world-clear arm exists.
            return at + Vec3::Z * MIN_ARM.max(delta.z + radius);
        };
        let ease = 1.0 - (-dt / 0.15).exp();
        let diff = swing - self.swing;
        let next = self.swing + diff.sin().atan2(diff.cos()) * ease;
        let height = self.lift + (lift - self.lift) * ease;
        // A sudden obstruction can invalidate the interpolated arm immediately.
        let (dir, len, floor, clear) = if self.swing == swing && self.lift == lift {
            safe
        } else if let Some(sample) = probe(next, height) {
            self.swing = next;
            self.lift = height;
            sample
        } else {
            self.swing = swing;
            self.lift = lift;
            safe
        };
        let target = if clear < len { len - clear + 6.0 } else { 0.0 };
        let tau = if target > self.pull_in { 0.035 } else { 0.25 };
        self.pull_in += (target - self.pull_in) * (1.0 - (-dt / tau).exp());
        self.pull_in = self.pull_in.clamp(len - clear, len - floor);
        at + dir * (len - self.pull_in)
    }

    fn update_air_pitch(&mut self, airborne: bool, bike_pitch: f32, dt: f32) -> f32 {
        let dt = dt.clamp(0.0, MAX_DT);
        if airborne {
            let target = CHASE_AIR_PITCH_MAX * bike_pitch.sin();
            let k = 1.0 - (-dt / CHASE_AIR_PITCH_TAU).exp();
            self.air_pitch += (target - self.air_pitch) * k;
            self.air_blend += (1.0 - self.air_blend) * (1.0 - (-dt / 0.12).exp());
        } else if self.air_blend > 0.0 || self.air_pitch.abs() > 1e-5 {
            let k = 1.0 - (-dt / CHASE_AIR_LEVEL_TAU).exp();
            self.air_pitch *= 1.0 - k;
            self.air_blend *= 1.0 - k;
            if self.air_blend < 1e-4 && self.air_pitch.abs() < 1e-4 {
                self.air_blend = 0.0;
                self.air_pitch = 0.0;
            }
        }
        let ground = CHASE_PITCH_SHARE * bike_pitch;
        ground * (1.0 - self.air_blend) + self.air_pitch * self.air_blend
    }
}

// [design] Bike crash follow camera: tracks the ragdoll pelvis from behind and above
// the throw direction at ~4.27 m (within 3.5-5 m; 70 game units/m), sphere-cast
// against the world like `Chase::clip_camera` and eased smoothly.
/// Height above the crash camera from which a ray looks down for the ground under it.
const CRASH_CAM_GROUND_PROBE: f32 = 200.0;
/// Extra gap kept between the crash camera's lens sphere and the ground.
const CRASH_CAM_GROUND_CLEARANCE: f32 = 6.0;
/// Most the ground check lifts the crash camera in one frame (game units).
const CRASH_CAM_MAX_GROUND_LIFT: f32 = 120.0;
const CRASH_CAM_PIVOT_UP: f32 = 18.0;
const CRASH_CAM_RADIUS: f32 = 10.0;
/// The arm's full length and its usual elevation: 4 m back and 1.25 m over the point watched.
const CRASH_CAM_ARM: f32 = 293.0;
const CRASH_CAM_RISE: f32 = 0.3;
const CRASH_CAM_STEEPEST: f32 = 1.5;
/// The nearest a wall or car brings the lens to the rider, and how far over a car or the wreck it passes.
const CRASH_CAM_NEAREST: f32 = 110.0;
const CRASH_CAM_PAD: f32 = 30.0;
/// Seconds a lower elevation stays clear before the camera comes down to it.
const CRASH_CAM_LOWER_WAIT: f32 = 0.5;
// A view this near the hips when the crash starts is the rider's own eyes (some 50 units), not the chase camera.
const CRASH_CAM_INSIDE: f32 = 100.0;
const CRASH_CAM_ROT_TAU: f32 = 0.08;
const CRASH_CAM_OFF_MOST: f32 = 10.0_f32.to_radians();
// [design] The view eases after the rider over this long, holds against a position that moves faster than this (units a
// second), and gives in to it after this long.
const CRASH_CAM_AIM_TIME: f32 = 0.15;
const CRASH_CAM_JUMP_SPEED: f32 = 4000.0;
const CRASH_CAM_HOLD: f32 = 0.25;

/// How far to the side of a wreck the crash camera begins to rise over it.
const OVER_MARGIN: f32 = 60.0;

/// A solid the crash camera stays out of that its physics body does not cover whole, such
/// as a car up to its roof: a box in game space.
#[derive(Clone, Copy, Debug)]
pub struct CameraBlock {
    pub center: Vec3,
    pub rot: Quat,
    pub half: Vec3,
}

impl CameraBlock {
    /// Whether `p` lies inside, `pad` units past its sides counted.
    #[cfg(test)]
    fn holds(&self, p: Vec3, pad: f32) -> bool {
        (self.rot.inverse() * (p - self.center)).abs().cmplt(self.half + pad).all()
    }

    /// The height of its highest corner.
    fn top(&self) -> f32 {
        let (x, y, z) = (self.rot * Vec3::X, self.rot * Vec3::Y, self.rot * Vec3::Z);
        self.center.z + (x.z * self.half.x).abs() + (y.z * self.half.y).abs() + (z.z * self.half.z).abs()
    }

    /// The height for an eye at `p` that passes `pad` over the box: `p.z` itself well clear of it to the side, and
    /// eased up over [`OVER_MARGIN`] as the eye comes to it, so that nothing steps.
    fn lifted(&self, p: Vec3, pad: f32) -> f32 {
        let (x, y) = (self.rot * Vec3::X, self.rot * Vec3::Y);
        let z = self.rot * Vec3::Z;
        let half = x.abs() * self.half.x + y.abs() * self.half.y + z.abs() * self.half.z;
        let aside = ((p - self.center).truncate().abs() - half.truncate() - pad).max(Vec2::ZERO).length();
        let near = (1.0 - aside / OVER_MARGIN).clamp(0.0, 1.0);
        p.z + (self.top() + pad - p.z).max(0.0) * near * near * (3.0 - 2.0 * near)
    }

    /// The share of `from` to `to` that is clear before the box, grown by `pad`, is met.
    fn clear(&self, from: Vec3, to: Vec3, pad: f32) -> f32 {
        let inverse = self.rot.inverse();
        let (a, d) = (inverse * (from - self.center), inverse * (to - from));
        let half = self.half + pad;
        let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
        for i in 0..3 {
            if d[i].abs() < 1e-6 {
                if a[i].abs() >= half[i] {
                    return 1.0;
                }
                continue;
            }
            let (near, far) = ((-half[i] - a[i]) / d[i], (half[i] - a[i]) / d[i]);
            enter = enter.max(near.min(far));
            leave = leave.min(near.max(far));
        }
        if enter < leave { enter } else { 1.0 }
    }
}

/// Bike-only third-person follow camera for the whole of a crash, from the throw to the rider standing
/// (`nvforever` `player_knockdown::follow`). It stays behind the throw, on one side; what stands in its way takes it
/// higher or closer, never round, and everything it does is eased.
#[derive(Clone, Copy, Debug)]
pub struct CrashCamera {
    /// The bike that was crashed.
    pub root: Entity,
    /// Where its wreck lies now. The lens goes over it; it does not pull the camera in, as a car or a wall does.
    pub wreck: Option<CameraBlock>,
    throw_dir: Vec2,
    chassis: Option<u32>,
    view: Option<CrashView>,
}

/// Where the crash camera is: an arm from the point it watches, each part sprung toward its goal.
#[derive(Clone, Copy, Debug)]
struct CrashView {
    /// Where the rider was last taken to be, and how long a jump away from there has been held off.
    rider: Vec3,
    held: f32,
    /// The point watched, over the pelvis, and how far it is raised out of a car.
    aim: [Spring; 3],
    over: Spring,
    /// The arm's angle from straight behind the throw, its elevation and its length.
    turn: Spring,
    rise: Spring,
    reach: Spring,
    /// The elevation being sought, and how long a lower one has been clear.
    goal: f32,
    lower_for: f32,
    /// How far the lens is lifted off the ground.
    ground: Spring,
    rot: Quat,
}

/// A critically damped spring: no overshoot and no step in speed, at any frame time.
#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    fn at(at: f32) -> Self {
        Self { at, speed: 0.0 }
    }

    /// Move toward `to`, getting most of the way in about `time` seconds.
    fn toward(&mut self, to: f32, time: f32, dt: f32) -> f32 {
        let rate = 2.0 / time;
        let x = rate * dt;
        let decay = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
        let off = self.at - to;
        let pull = (self.speed + rate * off) * dt;
        self.speed = (self.speed - rate * pull) * decay;
        self.at = to + (off + pull) * decay;
        self.at
    }
}

impl CrashCamera {
    pub fn new(crash: &RideCrash) -> Self {
        let throw_dir = Vec2::from_array(crash.throw_dir)
            .try_normalize()
            .unwrap_or(Vec2::X);
        Self {
            root: crash.root,
            wreck: None,
            throw_dir,
            chassis: crash.chassis,
            view: None,
        }
    }

    fn filter(&self, phys: &PhysState) -> fnv_phys::Filter {
        let mut filter = fnv_phys::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..default()
        };
        filter.exclude.extend(self.chassis.map(fnv_phys::Key::Ref));
        if let Some(c) = &phys.player {
            filter.exclude.push(c.key());
        }
        filter
    }

    /// How much of the arm from `from` along `dir` is clear of the world and of `blocks`.
    fn clear(phys: &mut PhysState, filter: &fnv_phys::Filter, from: Vec3, dir: Vec3, blocks: &[CameraBlock]) -> f32 {
        let start = fnv_collide::Iso {
            translation: from.to_array(),
            ..fnv_collide::Iso::IDENTITY
        };
        let clear = match phys.world.queries_no_hitvol().sweep(
            &fnv_collide::Shape::Sphere { radius: CRASH_CAM_RADIUS },
            &start,
            (dir * CRASH_CAM_ARM).to_array(),
            filter,
        ) {
            Ok(Some(hit)) => (CRASH_CAM_ARM * hit.fraction - 2.0).max(0.0),
            Ok(None) | Err(_) => CRASH_CAM_ARM,
        };
        blocks.iter().fold(clear, |clear, block| {
            clear.min(CRASH_CAM_ARM * block.clear(from, from + dir * CRASH_CAM_ARM, CRASH_CAM_RADIUS))
        })
    }

    /// Track `pelvis_game` (game space). The first frame starts from where `t` looks from.
    pub fn update(
        &mut self,
        phys: &mut PhysState,
        pelvis_game: [f32; 3],
        blocks: &[CameraBlock],
        dt: f32,
        t: &mut Transform,
    ) {
        let pelvis = Vec3::from_array(pelvis_game);
        if !pelvis.is_finite() || !t.translation.is_finite() {
            return;
        }
        let dt = dt.clamp(0.0, 0.1);
        let above = pelvis + Vec3::Z * CRASH_CAM_PIVOT_UP;
        let side = (-self.throw_dir.y).atan2(-self.throw_dir.x);
        let out = Vec3::from_array(space::to_game(t.translation)) - above;
        let flat = out.truncate().length();
        // Out of the rider's own eyes it is one cut to outside: sprung out of the head, the back filled the picture.
        let inside = self.view.is_none()
            && Vec3::from_array(space::to_game(t.translation)).distance(pelvis) < CRASH_CAM_INSIDE;
        let mut view = self.view.unwrap_or(CrashView {
            rider: pelvis,
            held: 0.0,
            aim: above.to_array().map(Spring::at),
            over: Spring::default(),
            // From the rider's own eyes there is no side to come from.
            turn: Spring::at(if flat > 30.0 && !inside { wrap_angle(out.y.atan2(out.x) - side) } else { 0.0 }),
            rise: Spring::at(out.z.atan2(flat).min(CRASH_CAM_STEEPEST)),
            reach: Spring::at(out.length()),
            goal: CRASH_CAM_RISE,
            lower_for: 0.0,
            ground: Spring::default(),
            rot: t.rotation,
        });
        // A body cannot be thrown that far in a picture: where one seems to be, the view holds to where it was.
        if view.rider.distance(pelvis) <= CRASH_CAM_JUMP_SPEED * dt + 30.0 || view.held > CRASH_CAM_HOLD {
            (view.rider, view.held) = (pelvis, 0.0);
        } else {
            view.held += dt;
        }
        let pelvis = view.rider;
        for (spring, to) in view.aim.iter_mut().zip((pelvis + Vec3::Z * CRASH_CAM_PIVOT_UP).to_array()) {
            spring.toward(to, CRASH_CAM_AIM_TIME, dt);
        }
        let aim = Vec3::new(view.aim[0].at, view.aim[1].at, view.aim[2].at);
        // Thrown onto a car: watch from over its roof, not from inside it.
        let over = blocks.iter().fold(0.0_f32, |over, block| over.max(block.lifted(aim, CRASH_CAM_PAD) - aim.z));
        let pivot = aim + Vec3::Z * view.over.toward(over, 0.1, dt);
        let turn = view.turn.toward(0.0, 0.4, dt);
        let filter = self.filter(phys);
        let along = |rise: f32| {
            let yaw = side + turn;
            Vec3::new(yaw.cos() * rise.cos(), yaw.sin() * rise.cos(), rise.sin())
        };
        // The lowest elevation with nearly the whole arm clear, else the clearest. It is taken at once going up, and
        // only after it has stayed clear going down, so that the camera never swaps between two places.
        let mut best = (CRASH_CAM_RISE, -1.0_f32);
        for rise in [CRASH_CAM_RISE, 0.52, 0.79, 1.05, 1.31, CRASH_CAM_STEEPEST] {
            let clear = Self::clear(phys, &filter, pivot, along(rise), blocks);
            if clear > best.1 {
                best = (rise, clear);
            }
            if clear >= 0.8 * CRASH_CAM_ARM {
                best = (rise, clear);
                break;
            }
        }
        view.lower_for = if best.0 < view.goal { view.lower_for + dt } else { 0.0 };
        if best.0 > view.goal || view.lower_for > CRASH_CAM_LOWER_WAIT {
            view.goal = best.0;
        }
        if inside {
            view.rise = Spring::at(view.goal);
        }
        let lowering = view.goal < view.rise.at;
        let rise = view.rise.toward(view.goal, if lowering { 0.6 } else { 0.25 }, dt);
        let dir = along(rise);
        let room = Self::clear(phys, &filter, pivot, dir, blocks).max(CRASH_CAM_NEAREST);
        if inside {
            view.reach = Spring::at(room);
        }
        let closing = room < view.reach.at;
        let reach = view.reach.toward(room, if closing { 0.1 } else { 0.35 }, dt);
        let mut eye = pivot + dir * reach;
        // Never inside a car or the wreck: over them, rising from a little to their side.
        for block in blocks.iter().chain(&self.wreck) {
            eye.z = block.lifted(eye, CRASH_CAM_PAD);
        }
        // The arm can slip under sloped ground: keep the lens above what lies under it.
        let mut lift = 0.0;
        let mut floor = f32::NEG_INFINITY;
        if let Some(hit) = phys.world.queries_no_hitvol().ray(
            (eye + Vec3::Z * CRASH_CAM_GROUND_PROBE).to_array(),
            [0.0, 0.0, -1.0],
            2.0 * CRASH_CAM_GROUND_PROBE,
            &filter,
        ) {
            let need = hit.point[2] + CRASH_CAM_RADIUS + CRASH_CAM_GROUND_CLEARANCE - eye.z;
            // A big rise means the ray met a roof or bridge deck above, not the ground.
            if need <= CRASH_CAM_MAX_GROUND_LIFT {
                lift = need.max(0.0);
                floor = hit.point[2] + CRASH_CAM_RADIUS;
            }
        }
        if inside {
            view.ground = Spring::at(lift);
        }
        let rising = lift > view.ground.at;
        eye.z += view.ground.toward(lift, if rising { 0.05 } else { 0.3 }, dt);
        // The lift trails ground that rises fast: the lens itself never goes in.
        eye.z = eye.z.max(floor);
        let eye_bevy = space::to_bevy(eye.to_array());
        let look = space::to_bevy((pivot - Vec3::Z * CRASH_CAM_PIVOT_UP).to_array()) - eye_bevy;
        if look.length_squared() > 1e-2 {
            let up = if look.normalize().y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
            let want = Transform::default().looking_to(look, up).rotation;
            let k = if inside { 1.0 } else { 1.0 - (-dt / CRASH_CAM_ROT_TAU).exp() };
            view.rot = view.rot.slerp(want, k).normalize();
        }
        // The sprung aim and the eased turn trail a fast throw: never so far that the rider leaves the picture.
        let rider = (space::to_bevy(pelvis.to_array()) - eye_bevy).normalize_or_zero();
        let ahead = view.rot * Vec3::NEG_Z;
        let off = ahead.angle_between(rider);
        if rider != Vec3::ZERO && off > CRASH_CAM_OFF_MOST {
            let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(ahead, rider), 1.0 - CRASH_CAM_OFF_MOST / off);
            view.rot = (turn * view.rot).normalize();
        }
        // Easing and turning between two level views leaves a roll in between: it has none.
        let ahead = view.rot * Vec3::NEG_Z;
        if ahead.y.abs() < 0.99 {
            view.rot = Transform::default().looking_to(ahead, Vec3::Y).rotation;
        }
        if eye_bevy.is_finite() && view.rot.is_finite() {
            self.view = Some(view);
            *t = Transform { translation: eye_bevy, rotation: view.rot, scale: Vec3::ONE };
        }
    }
}

impl RideToggle {
    /// What `SetRideHandling` asked for, taken for every ridden bike until asked again.
    pub fn set_handling(&mut self, asked: [f32; 12]) {
        let handling = RideHandling::from_script(asked);
        if handling != self.handling {
            info!("mod ride: handling {asked:?}");
            self.handling = handling;
        }
    }

    /// The fastest the lean may go into a turn, come up out of one and cross from one side to the other, degrees a
    /// second, and how fast that rate may build. `into` 0 is the stock ride.
    pub fn set_lean_limits(&mut self, [into, up, flick, accel]: [f32; 4]) {
        let [into, up, flick, accel] = [into, up, flick, accel].map(f32::to_radians);
        self.lean_limits = LeanLimits { into, up, flick, accel };
    }

    /// `SetRideWobble`: hits short of a throw that still kick the bike.
    pub fn set_wobble(&mut self, limits: [f32; 2]) {
        self.wobble_limits = limits;
        if limits[0] == 0.0 {
            if let Some(m) = &mut self.mounted {
                m.wobble = default();
            }
            for bike in self.remote_bikes.values_mut() {
                bike.wobble = default();
            }
        }
    }

    /// The rider's pose in a turn: torso roll (degrees), hip shift (units) and head level share.
    pub fn set_rider_style(&mut self, [roll_degrees, hips, level]: [f32; 3]) {
        self.rider_style = Some(RiderStyle { roll: roll_degrees.to_radians(), hips, level: level.clamp(0.0, 1.0) });
    }

    /// The share of the suspension's damping a hard landing takes away for a moment, so that the bike comes back up.
    pub fn set_landing_rebound(&mut self, share: f32) {
        self.landing_rebound = share.clamp(0.0, 1.0);
    }

    pub(crate) fn has_ride_fov(&self) -> bool {
        self.fov.is_some()
    }

    pub(crate) fn restore_fov(&mut self, projection: Option<&mut Projection>) {
        if let (Some((base, applied)), Some(Projection::Perspective(p))) =
            (self.fov.take(), projection)
        {
            if p.fov == applied {
                p.fov = base;
            }
        }
    }

    fn finish_ride_view(
        &self,
        phys: &mut PhysState,
        third: bool,
        t: &mut Transform,
    ) {
        let Some(mount) = self.mounted.as_ref() else { return };
        let Some(bridge) = &mount.view_bridge else { return };
        let root = mount.root;
        let basis = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let rotation = basis * t.rotation * basis.inverse();
        let layers = bridge.record_ride_view(
            self.driver_generation, (!third, space::to_game(t.translation), rotation.to_array()),
        ).into_values();
        if third {
            return;
        }
        let mut offset = Vec3::ZERO;
        let mut angles = Vec3::ZERO;
        for layer in layers.filter(|layer| layer.generation == self.driver_generation) {
            offset += Vec3::from_array(layer.offset);
            angles += Vec3::from_array(layer.angles);
        }
        if offset != Vec3::ZERO {
            let arm = rotation * offset.clamp_length_max(12.0);
            let mut filter = fnv_phys::Filter {
                exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()),
                ..default()
            };
            filter.exclude.extend(self.chassis_ref(root).map(fnv_phys::Key::Ref));
            if let Some(player) = &phys.player {
                filter.exclude.push(player.key());
            }
            let from = fnv_collide::Iso {
                translation: space::to_game(t.translation),
                ..fnv_collide::Iso::IDENTITY
            };
            // Reject blocked offsets and query errors. The original eye remains valid.
            if matches!(phys.world.queries_no_hitvol().sweep(
                &fnv_collide::Shape::Sphere { radius: 3.0 }, &from, arm.to_array(), &filter,
            ), Ok(None)) {
                t.translation += space::to_bevy(arm.to_array());
            }
        }
        if angles != Vec3::ZERO {
            let a = angles.clamp_length_max(0.25);
            t.rotation *= Quat::from_euler(EulerRot::YXZ, -a.y, a.x, a.z);
        }
    }

    pub(crate) fn camera(
        &mut self,
        phys: &mut PhysState,
        player: &Player,
        third: bool,
        dt: f32,
        t: &mut Transform,
        projection: Option<&mut Projection>,
    ) {
        if let (Some(rear), Some(pose)) = (&mut self.host_pillion, self.local_pillion_pose) {
            if third {
                let orbit = CameraOrbit {
                    at: pose.eye,
                    center: pose.bike_origin + pose.bike_frame * Vec3::Z * HALF[2],
                    yaw: FRAC_PI_2 - pose.heading,
                    offset: pose.heading - player.heading,
                    distance: 4.0 * UNITS_PER_M,
                };
                let eye = rear.chase.clip_camera(phys, self.chassis.get(&rear.root).copied(), &orbit, dt);
                orbit.aim(eye, t);
            } else {
                t.translation = space::to_bevy(pose.eye.to_array());
                t.rotation = space::look_rotation(player.heading, player.pitch);
            }
            return;
        }
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        static ON: std::sync::Once = std::sync::Once::new();
        ON.call_once(|| info!("mod ride: camera on"));
        if !third {
            // Coming back from third person is a cut: start on the bike's pitch in the air, on
            // the hill otherwise.
            if m.chase.take().is_some() {
                m.fp_hill = m.suspension.grade;
                if m.suspension.airborne() {
                    m.fp_air_pitch = m.drawn_pitch();
                    m.fp_air_limit = 0.0;
                } else {
                    m.fp_air_pitch = m.fp_hill;
                    m.fp_tip = m.stunt_tip();
                }
            }
            m.motion = default();
            let dt = dt.clamp(0.0, MAX_DT);
            // [design] On the ground the view lies along the hill with the bike, so the road
            // ahead stays in it, up or down.
            m.fp_hill += (m.suspension.grade - m.fp_hill) * (1.0 - (-dt / FP_HILL_TAU).exp());
            let hill = m.fp_hill;
            let tip = m.stunt_tip();
            if m.suspension.airborne() {
                let pitch = m.drawn_pitch();
                // Off the ground out of a stunt the view goes on from where it was.
                m.fp_air_pitch += std::mem::take(&mut m.fp_tip);
                m.fp_tip_limit = 0.0;
                m.fp_air_pitch = follow_air_pitch(m.fp_air_pitch, &mut m.fp_air_limit, pitch, dt);
                (m.fp_flown, m.fp_landing) = (Some(pitch), None);
            } else if let Some(pitch) = m.fp_flown.take() {
                m.fp_landing = Some(Landing::after(m.fp_air_pitch - hill - tip, pitch - hill - tip));
            }
            // Coming down, the view turns with the bike as it is drawn, then comes to the hill.
            let drawn = m.drawn_pitch();
            if let Some(landing) = m.fp_landing.as_mut() {
                m.fp_air_pitch = hill + landing.pitch(drawn - hill - tip, dt);
                if landing.over() {
                    m.fp_landing = None;
                    m.fp_air_pitch = hill;
                }
            } else if !m.suspension.airborne() && (m.fp_air_pitch - hill).abs() > 1e-5 {
                let off = wrap_angle(m.fp_air_pitch - hill) * (-dt / CHASE_AIR_LEVEL_TAU).exp();
                m.fp_air_pitch = hill + if off.abs() < 1e-4 { 0.0 } else { off };
            }
            // The next takeoff takes its own limit, wherever the view is then.
            if !m.suspension.airborne() {
                m.fp_air_limit = 0.0;
                // Coming down on one wheel, the landing eases what is left besides this.
                m.fp_tip = if m.fp_landing.is_some() {
                    tip
                } else {
                    follow_air_pitch(m.fp_tip, &mut m.fp_tip_limit, tip, dt)
                };
            }
            t.translation = space::to_bevy(m.pose.eye.to_array());
            // [design] One third of the rider's bank.
            let lean = m.drawn_lean();
            let roll = if m.suspension.airborne() { lean.sin() / 3.0 } else { lean / 3.0 };
            let pitch = if m.look_stale { REST_PITCH } else { player.pitch };
            // The bike's pitch turns the view about the bike's own side axis, so a look to the
            // side on a hill leans with the bike and does not point at the sky.
            let bike = space::look_rotation(std::f32::consts::FRAC_PI_2 - m.drawn_yaw(), 0.0);
            t.rotation = bike
                * Quat::from_rotation_x(m.fp_air_pitch + m.fp_tip)
                * bike.inverse()
                * space::look_rotation(player.heading, pitch)
                * Quat::from_rotation_z(roll);
            self.finish_ride_view(phys, third, t);
            return;
        }
        m.fp_air_pitch = 0.0;
        m.fp_tip = 0.0;
        m.fp_tip_limit = 0.0;
        m.fp_air_limit = 0.0;
        (m.fp_flown, m.fp_landing) = (None, None);
        let yaw = m.drawn_yaw();
        m.look_stale = true;
        let chase = m.chase.get_or_insert(Chase {
            yaw,
            ..default()
        });
        // Drive yaw is continuous. Only the chase angle trails turns.
        let feel = m.suspension.feel;
        chase.yaw += (yaw - chase.yaw) * (1.0 - (-dt / (CHASE_YAW_TAU * feel.chase_lag)).exp());
        let speed = (m.speed.abs() / self.speed_limit.unwrap_or(DEFAULT_TOP_SPEED)).min(1.0);
        let (angle, distance) = match self.orbit {
            Some((offset, distance)) => (yaw + offset, distance),
            None => (chase.yaw, (4.0 + 0.8 * speed * feel.chase_pullback) * 70.0),
        };
        // Sweep from over the bike, at the rider's height, so the reverse sightline stays clear.
        let base = m.pos + m.draw_shift;
        let orbit = CameraOrbit {
            at: upright_eye(base, m.pose.eye, yaw),
            center: base + (m.pose.eye - m.pose.rider).normalize_or_zero() * HALF[2],
            yaw,
            offset: angle - yaw,
            distance,
        };
        let eye = chase.clip_camera(phys, self.chassis.get(&m.root).copied(), &orbit, dt);
        orbit.aim(eye, t);
        let bump = m.motion.pitch(speed, dt);
        let pitch_follow = chase.update_air_pitch(m.suspension.airborne(), m.suspension.pitch, dt);
        let cam_pitch = bump + pitch_follow;
        let lean = m.drawn_lean();
        let cam_roll = ROLL_SHARE * if m.suspension.airborne() { lean.sin() } else { lean };
        if self.orbit.is_none() {
            if speed > 0.0 || cam_pitch != 0.0 || m.pose.lean != 0.0 {
                static ON: std::sync::Once = std::sync::Once::new();
                ON.call_once(|| info!("mod ride: camera feel on"));
            }
            t.rotation *= Quat::from_rotation_z(cam_roll) * Quat::from_rotation_x(cam_pitch);
            if let Some(Projection::Perspective(p)) = projection {
                let base = p.fov;
                p.fov += speed * FOV_GAIN;
                self.fov = Some((base, p.fov));
            }
        }
        self.finish_ride_view(phys, third, t);
    }

    pub fn log_pose(&self, rig: &str, hands: [Option<Vec3>; 2]) {
        let Some(m) = self.mounted.as_ref().filter(|_| self.enabled) else {
            return;
        };
        let sweep = match &m.sweep {
            Sweep::Steep => "steep".to_owned(),
            Sweep::Idle => "idle".to_owned(),
            Sweep::Error => "error".to_owned(),
            Sweep::Clear(d) => format!("clear {d:.3}"),
            Sweep::Hit(d, _, hit) => format!("hit {d:.3} {:?} n={:.2?}", hit.owner, hit.normal),
            Sweep::Loose(d, _, mass, hit) => format!("loose {d:.3} {mass:.1} {:?}", hit.owner),
        };
        let spin_f = m.wheel_spin[0].to_degrees().rem_euclid(360.0);
        let spin_r = m.wheel_spin[1].to_degrees().rem_euclid(360.0);
        if m.suspension.feel != RideFeel::default() {
            info!("mod ride: steer={:.3} slip_deg={:.2} chase_lag_deg={:.2}",
                m.controls.steer, m.slip.to_degrees(),
                m.chase.as_ref().map_or(0.0, |c| (m.yaw - c.yaw).to_degrees()));
        }
        info!("mod ride: pos={:.2?} yaw={:.3} speed={:.2} throttle={:.2} sweep={} rider={:.2?} eye={:.2?} rig={} grips={:.2?} hands={:.2?} lean_deg={:.2} wheel_f_angle={spin_f:.2} wheel_r_angle={spin_r:.2} wheel_f_found={} wheel_r_found={} pitch_deg={:.2} vz={:.2} comp_f={:.3} comp_r={:.3} airborne={}",
            m.pos, m.yaw, m.speed, m.controls.gas, sweep, m.pose.rider, m.pose.eye, rig, m.pose.grips, hands,
            m.pose.lean.to_degrees(), m.wheels[0].is_some(), m.wheels[1].is_some(),
            m.suspension.pitch.to_degrees(), m.suspension.vz, m.suspension.comp[0], m.suspension.comp[1], m.suspension.airborne());
    }

    pub fn remote_driver(&self, root: Entity) -> Option<u32> {
        self.remote_bikes.get(&root).map(|r| r.actor)
    }

    /// A mesh mount alone does not identify a live player or their seat.
    pub fn confirm_pillion_drivers(&mut self, mut confirmed: impl FnMut(Entity, u32) -> Option<u64>) {
        for (&root, bike) in &mut self.remote_bikes {
            bike.pillion_token = confirmed(root, bike.actor);
        }
    }

    /// Seat another player on a bike that lies on the ground, turned as `rotation` (Bevy space): it
    /// is stood up under them, as [`mount`] does for the player here. False for a bike that stands.
    pub fn reserve_lying(&mut self, root: Entity, actor: u32, rotation: Quat, rise: Option<RideRise>) -> bool {
        let (.., lies) = bike_angles(rotation);
        let taken = self.remote_bikes.contains_key(&root) || self.parked.contains_key(&root) || self.mounted_root() == Some(root);
        if taken || lies.abs() <= LYING_LEAN {
            return false;
        }
        let downed = self.downed.remove(&root);
        let wheelbase_m = downed.as_ref().map(|d| d.suspension.wheelbase_m).or_else(|| self.lying.remove(&root));
        self.parked.insert(root, Suspension {
            wheelbase_m: wheelbase_m.unwrap_or(DEFAULT_WHEELBASE_M),
            comp: SAG,
            ..default()
        });
        let generation = self.new_generation();
        let (bars, wheels) = downed.map(|d| (d.steering, d.wheels)).unwrap_or_default();
        let stand = Some(rise.map_or_else(|| Settle::new(lies), |rise| Settle::rising(lies, rise)));
        self.remote_bikes.insert(root, RemoteBike { actor, generation, lean: lies, stand, bars, wheels, ..default() });
        true
    }

    pub fn has_thrown_guests(&self) -> bool {
        !self.thrown_guests.is_empty()
    }

    /// Whether `actor` was thrown off a bike and has not been taken off it yet.
    pub fn is_being_thrown(&self, actor: u32) -> bool {
        self.thrown_guests.iter().any(|t| t.actor == actor)
    }

    /// The riders thrown off bikes since the last call.
    pub fn take_thrown_guests(&mut self) -> Vec<ThrownGuest> {
        std::mem::take(&mut self.thrown_guests)
    }

    pub fn reserve_driver(&mut self, root: Entity, actor: u32) -> bool {
        if self.remote_bikes.contains_key(&root) {
            return false;
        }
        let Some(parked) = self.parked.get_mut(&root) else { return false };
        let (lean, steering) = (parked.stand_lean, parked.bars_turn());
        parked.settle = None;
        let bars = parked.bars.take().map(|(node, _, rest)| (node, rest));
        let wheels = std::mem::take(&mut parked.wheels);
        let stand = (lean != 0.0).then(|| Settle::new(lean));
        let generation = self.new_generation();
        self.remote_bikes.insert(root, RemoteBike { actor, generation, lean, steering, bar_angle: steering, stand, bars, wheels, ..default() });
        true
    }

    pub fn update_driver_actor(&mut self, root: Entity, actor: u32) {
        if let Some(r) = self.remote_bikes.get_mut(&root) {
            r.actor = actor;
        }
    }

    /// The console's `bike launch` for the bike another player drives, which this game moves:
    /// the bike and how far to lift it clear of the ground. None: they drive none, or it is
    /// still being stood up under them.
    fn launch_remote(&mut self, actor: u32, speed: f32, up: f32) -> Option<(Entity, f32)> {
        let (&root, bike) = self.remote_bikes.iter_mut().find(|(_, bike)| bike.actor == actor)?;
        if bike.stand.as_ref().is_some_and(Settle::lying) {
            return None;
        }
        let suspension = self.parked.get_mut(&root)?;
        let lift = suspension.sag(0).max(suspension.sag(1)) + 2.0;
        bike.speed = speed;
        // The next step takes the heading it flies in from the bike.
        bike.flight_yaw = None;
        suspension.vz = up;
        suspension.comp = [0.0; 2];
        suspension.pitch_mode = PitchMode::Grounded;
        suspension.peak_rel_pitch = 0.0;
        Some((root, lift))
    }

    pub fn remote_generation(&self, root: Entity) -> Option<u32> {
        self.remote_bikes.get(&root).map(|r| r.generation)
    }

    pub fn remote_speed_kmh(&self, root: Entity) -> Option<f32> {
        self.remote_bikes.get(&root).map(|r| r.speed.abs() / UNITS_PER_M * 3.6)
    }

    pub fn remote_forward_speed(&self, root: Entity) -> Option<f32> {
        self.remote_bikes.get(&root).map(|r| r.speed)
    }

    /// A guest driver shares the passenger pose path, but only the driver gets speed.
    pub fn lamp_driver_root(&self) -> Option<Entity> {
        self.mounted_root().or_else(|| self.guest_driver_speed.and(self.local_pillion))
    }

    pub fn remote_lamp_signals(&self, root: Entity) -> Option<(bool, bool)> {
        self.remote_bikes.get(&root).map(|r| {
            (r.controls.brake > 0.05 || r.controls.handbrake || r.age > 0.4, r.speed < -5.0)
        })
    }

    /// Signed km/h from the host, negative in reverse.
    pub fn set_guest_driver_speed(&mut self, speed: Option<f32>) {
        self.guest_driver_speed = speed;
    }

    pub fn mirrored_driver_speed(&self) -> Option<f32> { self.guest_driver_speed }

    pub fn release_driver(&mut self, root: Entity) {
        if let (Some(bike), Some(parked)) = (self.remote_bikes.remove(&root), self.parked.get_mut(&root)) {
            bike.park(parked);
        }
    }

    /// Release only this guest's bike seats, including a temporary puppet.
    pub fn release_guest_rider(&mut self, actors: [u32; 2]) {
        let drivers: Vec<_> = self.remote_bikes.iter()
            .filter_map(|(&root, bike)| actors.contains(&bike.actor).then_some(root)).collect();
        for root in drivers {
            self.release_driver(root);
        }
        let passengers: Vec<_> = self.pillion.iter()
            .filter_map(|(&root, actor)| actors.contains(actor).then_some(root)).collect();
        for root in passengers {
            self.set_pillion(root, None);
        }
        self.thrown_guests.retain(|t| !actors.contains(&t.actor));
    }

    pub fn clear_remote_drivers(&mut self) {
        for (root, bike) in self.remote_bikes.drain() {
            if let Some(parked) = self.parked.get_mut(&root) {
                bike.park(parked);
            }
        }
    }

    /// How far the bars of `root` are turned, radians, positive to the left, whoever rides it.
    pub fn bars_turn(&self, root: Entity) -> f32 {
        if let Some(m) = self.mounted.as_ref().filter(|m| m.root == root) {
            return bars_with_wobble(m.bar_angle, m.wobble);
        }
        if let Some(r) = self.remote_bikes.get(&root) {
            return bars_with_wobble(r.bar_angle, r.wobble);
        }
        self.parked.get(&root).map_or(0.0, Suspension::bars_turn)
    }

    /// The bars and wheels of `root`, whoever rides it, for the other players to draw.
    pub fn parts(&self, root: Entity) -> PartsWire {
        let bars = self.bars_turn(root) / BARS_MOST;
        let skid = self.mounted.as_ref().filter(|m| m.root == root).map(|m| m.contacts.map(|c| c.slip))
            .or_else(|| self.remote_bikes.get(&root).map(|r| r.skid))
            .unwrap_or_default();
        let (speeds, springs, give) = if let Some(m) = self.mounted.as_ref().filter(|m| m.root == root) {
            (m.wheel_speed, Some(&m.suspension), m.give[0][0])
        } else if let Some(r) = self.remote_bikes.get(&root) {
            (r.wheel_speed, self.parked.get(&root), 0.0)
        } else if let Some(d) = self.downed.get(&root) {
            ([d.wheel_speed; 2], None, 0.0)
        } else {
            ([0.0; 2], None, 0.0)
        };
        PartsWire::new(bars, (0..2).map(|i| WheelMotion {
            speed: speeds[i] / WHEEL_ROLL,
            travel: springs.map_or(0.0, |s| s.comp[i] - s.sag(i) + give),
            slip: skid[i],
            grounded: springs.is_none_or(|s| s.comp[i] > 0.0),
        }))
    }

    /// The wheels of the bike a co-op guest sits on, for its mod: `parts` from the host, on the
    /// ground under the `hubs` (game space) of the front and rear wheel as they are drawn.
    pub fn feel_wheels(&mut self, phys: Option<&mut PhysState>, root: Entity, hubs: [Option<Vec3>; 2], parts: &VehicleParts) {
        if self.local_pillion != Some(root) {
            return;
        }
        self.guest_wheels = default();
        self.guest_airborne = parts.wheels[..2].iter().all(|w| !w.grounded);
        let Some(phys) = phys else { return };
        let filter = road_filter(phys, self.chassis_ref(root));
        for ((felt, hub), wheel) in self.guest_wheels.iter_mut().zip(hubs).zip(parts.wheels) {
            let Some(hub) = hub.filter(|_| wheel.grounded) else { continue };
            let hit = phys.world.queries_no_hitvol()
                .ray(hub.to_array(), Vec3::NEG_Z.to_array(), WHEEL_ROLL + STEP_HEIGHT, &filter);
            if let Some(hit) = hit {
                *felt = fnv_codemod::phase2d::RideWheel {
                    grounded: true,
                    point: hit.point,
                    slip: wheel.slip,
                    surface: phys.world.wheel_material(&hit).1.as_str(),
                };
            }
        }
    }

    /// After [`Self::feel_wheels`], `dt` seconds after the last: how fast the bike a co-op guest
    /// sits on, drawn at the height `z`, falls, and how fast it came down once its wheels are
    /// back on the ground.
    pub fn feel_fall(&mut self, root: Entity, z: f32, dt: f32) {
        if self.local_pillion != Some(root) {
            return;
        }
        let last = self.guest_height.replace(z);
        if !self.guest_airborne {
            if let Some((_, most)) = self.guest_fall.take() {
                self.landing_fall = most;
            }
            return;
        }
        let Some(last) = last.filter(|_| dt > 0.0) else { return };
        let rate = (last - z) / dt;
        // [design] No fall: the bike was put somewhere else.
        if rate.abs() > 6000.0 {
            return;
        }
        let (now, most) = self.guest_fall.unwrap_or((rate, 0.0));
        let now = now + (rate - now) * (1.0 - (-dt / 0.05).exp());
        self.guest_fall = Some((now, most.max(now)));
    }

    /// How fast the bike the local player is on came down at its last touchdown, units a second:
    /// 0 while it is in the air.
    fn landing_speed(&self) -> f32 {
        let aloft = self.guest_airborne || self.mounted.as_ref().is_some_and(|m| m.suspension.airborne());
        if aloft { 0.0 } else { self.landing_fall }
    }

    /// A co-op guest at the bars of `root` stands on the left foot when the bike stops, as the
    /// rider of an own bike does: `pose` with that foot on the ground. `speed` in game units a
    /// second.
    pub fn rest_on_foot(&mut self, phys: Option<&mut PhysState>, root: Entity, pose: RidePose, speed: f32, dt: f32) -> RidePose {
        let bike = self.chassis_ref(root);
        self.guest_foot.rest(phys, bike, pose, speed, dt)
    }

    /// [`Self::rest_on_foot`] for the body of another player who drives `root`, on this screen.
    pub fn rest_driver_on_foot(&mut self, phys: Option<&mut PhysState>, root: Entity, pose: RidePose, speed: f32, dt: f32) -> RidePose {
        let bike = self.chassis_ref(root);
        self.driver_feet.entry(root).or_default().rest(phys, bike, pose, speed, dt)
    }

    /// Forget the feet of drivers who are on none of `driven` any more.
    pub fn keep_driver_feet(&mut self, driven: &[Entity]) {
        self.driver_feet.retain(|root, _| driven.contains(root));
    }

    /// The gas and brake another player holds on the bike this game moves for them. A guest is
    /// not told them: none.
    pub fn remote_held(&self, root: Entity) -> (f32, f32) {
        self.remote_bikes.get(&root).map_or((0.0, 0.0), |r| (r.controls.gas, r.controls.brake))
    }

    /// Who drives `root`, on a co-op guest by the host's word.
    pub fn set_driver_elsewhere(&mut self, root: Entity, actor: Option<u32>) {
        match actor {
            Some(id) => self.drivers_elsewhere.insert(root, id),
            None => self.drivers_elsewhere.remove(&root),
        };
    }

    pub fn clear_drivers_elsewhere(&mut self) {
        self.drivers_elsewhere.clear();
    }

    fn riders(&self, root: Entity) -> [Option<u32>; 2] {
        [self.remote_driver(root).or_else(|| self.drivers_elsewhere.get(&root).copied()), self.pillion(root)]
    }

    /// The bike `actor` sits on, while it has a seat left: they are part of it for somebody who
    /// aims at it to get on.
    fn seat_left_beside(&self, actor: u32) -> Option<Entity> {
        self.remote_bikes.keys().chain(self.drivers_elsewhere.keys()).chain(self.pillion.keys()).copied().find(|&root| {
            let riders = self.riders(root);
            riders.contains(&Some(actor)) && riders.contains(&None)
        })
    }

    #[cfg(test)]
    pub(crate) fn aimed_for_test(driver: u32) -> Self {
        let root = Entity::PLACEHOLDER;
        Self { enabled: true, aimed: Some(root), drivers_elsewhere: [(root, driver)].into(), ..default() }
    }

    /// Whether the player has the prompt of the bike `actor` sits on.
    pub fn aimed_past(&self, actor: u32) -> bool {
        self.enabled && self.aimed.is_some_and(|root| self.riders(root).contains(&Some(actor)))
    }

    /// The bikes that by the host's word somebody drives or that lie on the ground
    /// ([`STAND_LYING_UP`]), on a co-op guest: their stands are up and the host sets their pose.
    pub fn set_stand_up_elsewhere(&mut self, bikes: impl IntoIterator<Item = Entity>) {
        self.stand_up_elsewhere.clear();
        self.stand_up_elsewhere.extend(bikes);
    }

    /// Every bike on a co-op guest as the host has it: whether somebody drives it, and its frame.
    /// One that lies there when somebody gets on is being stood up until it is.
    pub fn follow_bikes_elsewhere(&mut self, bikes: impl IntoIterator<Item = (Entity, bool, Quat)>) {
        let before = std::mem::take(&mut self.lying_elsewhere);
        self.lying_elsewhere.extend(bikes.into_iter().filter_map(|(root, driven, frame)| {
            let lies = bike_angles(bike_rotation_from_frame(frame)).2.abs();
            let there = if driven { before.contains_key(&root) && lies > REST_BANK } else { lies > LYING_LEAN };
            there.then_some((root, driven))
        }));
    }

    pub fn bike_input(&self) -> (f32, f32, f32, bool) {
        let c = self.guest_controls;
        (c.gas, c.steer, c.brake, c.handbrake)
    }

    /// How far a co-op guest at the bars leans forward (1) or back (-1).
    pub fn rider_weight(&self) -> f32 {
        self.guest_controls.weight_shift
    }

    /// A menu neutralizes both halves of a remote sample. A weight packet
    /// alone must never refresh the timeout of the last pedal packet.
    pub fn release_remote_input(&mut self, root: Entity) {
        if let Some(r) = self.remote_bikes.get_mut(&root) {
            r.controls = RideControls::default();
            r.weight = 0.0;
        }
    }

    /// Another player leans on the bike this game moves for them.
    pub fn shift_remote(&mut self, root: Entity, weight: f32) {
        if let Some(r) = self.remote_bikes.get_mut(&root) {
            r.weight = if weight.is_finite() { weight.clamp(-1.0, 1.0) } else { 0.0 };
        }
    }

    pub fn drive_remote(&mut self, root: Entity, gas: f32, steer: f32, brake: f32, handbrake: bool) {
        if let Some(r) = self.remote_bikes.get_mut(&root) {
            r.controls = RideControls { gas, steer, brake, handbrake, ..default() };
            r.age = 0.0;
        }
    }

    /// While a bike is stood up off the ground: its frame once it is up. Whoever stands it up is
    /// placed by this; only the hands go with the bike. `frame` is the one it is drawn at.
    pub fn rising_frame(&self, root: Entity, frame: Quat) -> Option<Quat> {
        let another = self.remote_bikes.get(&root).is_some_and(|r| r.stand.as_ref().is_some_and(Settle::lying));
        if another || self.lying_elsewhere.get(&root) == Some(&true) {
            // The last of the way they go with the bike, so nothing jumps once it stands.
            let (yaw, pitch, lean) = bike_angles(bike_rotation_from_frame(frame));
            return Some(bike_frame_from_rotation(bike_rotation(yaw, pitch, lean.clamp(-REST_BANK, REST_BANK))));
        }
        let m = self.mounted.as_ref().filter(|m| m.root == root)?;
        m.stand.as_ref().filter(|s| s.lying())?;
        Some(bike_frame_from_rotation(bike_rotation(m.yaw, m.suspension.pitch, m.pose.lean)))
    }

    pub fn mounted_root(&self) -> Option<Entity> {
        self.mounted.as_ref().filter(|_| self.enabled).map(|m| m.root)
    }

    /// Whether the driver gets off now. A rolling bike brakes first; a second press while it
    /// does gets off at once.
    fn gets_off(&mut self, pressed: bool, rolls: bool) -> bool {
        let now = if self.leaving { pressed || !rolls } else { pressed && !rolls };
        self.leaving = !now && (self.leaving || pressed);
        now
    }

    /// The keyframed chassis collider (`fnv_phys::Key::Ref` id) of a bike root, if it has
    /// one: camera rays that frame the bike leave its own body out with it.
    pub fn chassis_ref(&self, root: Entity) -> Option<u32> {
        self.chassis.get(&root).copied()
    }

    /// Whether a bike carries the local player: driving it or behind, as host or guest.
    pub fn carries_player(&self) -> bool {
        self.mounted.is_some() || self.local_pillion.is_some()
    }

    /// Whether the local player is actively riding a motorcycle.
    pub fn is_mounted(&self) -> bool {
        self.enabled && self.mounted.is_some()
    }

    /// Whether the mounted motorcycle's brake input is currently active.
    pub fn is_braking(&self) -> bool {
        self.mounted
            .as_ref()
            .filter(|_| self.enabled)
            .is_some_and(|m| m.controls.brake > 0.05 || m.controls.handbrake)
    }

    /// Whether the mounted motorcycle is currently reversing.
    pub fn is_reversing(&self) -> bool {
        self.mounted
            .as_ref()
            .filter(|_| self.enabled)
            .is_some_and(|m| m.speed < -5.0)
    }

    pub fn pose(&self) -> Option<RidePose> {
        self.mounted
            .as_ref()
            .filter(|_| self.enabled)
            .map(|m| RidePose { style: self.rider_style, ..m.pose })
            .or(self.local_pillion_pose)
    }

    /// Mounted bike `(root, game_pos, yaw, speed_units_per_sec)` when the local player rides.
    pub fn mounted_info(&self) -> Option<(Entity, Vec3, f32, f32)> {
        self.mounted
            .as_ref()
            .filter(|_| self.enabled)
            .map(|m| (m.root, m.pos, m.yaw, m.speed))
    }

    fn new_generation(&mut self) -> u32 {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.next_generation
    }

    pub fn passenger_generation(&self, root: Entity) -> Option<u32> {
        self.passenger_generations.get(&root).copied()
    }

    /// Set or clear the pillion occupant for a motorcycle root entity.
    pub fn set_pillion(&mut self, root: Entity, actor: Option<u32>) {
        match actor {
            Some(id) => {
                if self.pillion.insert(root, id) != Some(id) {
                    let generation = self.new_generation();
                    self.passenger_generations.insert(root, generation);
                }
            }
            None => {
                self.pillion.remove(&root);
                self.passenger_generations.remove(&root);
            }
        }
    }

    /// Current pillion occupant on `root`, if any.
    pub fn pillion(&self, root: Entity) -> Option<u32> {
        self.pillion.get(&root).copied()
    }

    /// Called after the seat table and guest liveness have been refreshed.
    pub fn host_pillion_live(&self) -> bool {
        let Some(rear) = &self.host_pillion else { return false };
        self.enabled && !self.coop_guest && self.local_pillion == Some(rear.root)
            && self.pillion(rear.root) == Some(FormId::PLAYER_REF.0)
            && self.remote_bikes.get(&rear.root).is_some_and(|driver| {
                driver.generation == rear.driver_generation
                    && driver.pillion_token == Some(rear.token.get())
                    && Some(driver.actor) == self.pillion_driver
            })
    }

    pub fn host_pillion_root(&self) -> Option<Entity> {
        self.host_pillion.as_ref().map(|rear| rear.root)
    }

    /// The bike threw the local player off behind another player, and the fall has not started.
    pub fn host_pillion_thrown(&self, root: Entity) -> bool {
        self.host_pillion.as_ref().is_some_and(|rear| rear.thrown && rear.root == root)
    }

    /// The local player, knocked down off the seat behind another player: gives the seat up
    /// where the bike threw them, and how they sat.
    pub fn fall_off_host_pillion(
        &mut self,
        seat: Option<&mut PlayerSeat>,
        phys: Option<&mut PhysState>,
        bridge: Option<&crate::codemod_p2d::Phase2dBridge>,
    ) -> Option<RidePose> {
        let pose = self.local_pillion_pose;
        // No spot beside the bike: the body goes from the seat.
        self.leave_host_pillion(seat, None, None, bridge);
        if let Some(c) = phys.and_then(|p| p.player.as_mut()) {
            c.carrier = None;
        }
        pose
    }

    /// Leave only our own reservation. A load or travel already chose the new feet.
    pub fn leave_host_pillion(
        &mut self,
        seat: Option<&mut PlayerSeat>,
        mut player: Option<&mut Player>,
        phys: Option<&mut PhysState>,
        bridge: Option<&crate::codemod_p2d::Phase2dBridge>,
    ) {
        let Some(rear) = self.host_pillion.take() else { return };
        let pose = self.local_pillion_pose;
        if self.pillion(rear.root) == Some(FormId::PLAYER_REF.0) {
            self.set_pillion(rear.root, None);
        }
        self.set_local_pillion(None, None);
        self.leaving = false;
        if let Some(bridge) = bridge {
            bridge.answer_use(rear.token, UseState::Idle);
        }
        let Some(seat) = seat else { return };
        if seat.on.is_some() || seat.attached || bridge.is_some_and(|b| b.holds_player()) {
            return;
        }
        if let Some(p) = player.as_deref_mut() {
            p.body_eye = None;
        }
        let step_off = seat.hold.take().is_some() && !seat.moved_away;
        seat.seated = false;
        seat.game = false;
        seat.leave = false;
        seat.look = [0.0; 2];
        seat.aloft = false;
        seat.speed = 0.0;
        let Some(phys) = phys else { return };
        if let Some(c) = phys.player.as_mut() {
            c.carrier = None;
        }
        if let (true, Some(pose), Some(player)) = (step_off, pose, player) {
            let rot = Quat::from_rotation_z(-pose.heading);
            let spot = find_safe_dismount_spot(phys, pose.bike_origin.to_array(), rot.to_array(), [GET_OFF_SIDE, 0.0, 24.0]);
            place_dismounted_player(phys, player, spot);
        }
    }

    /// Mark whether this client is a co-op guest so bike activation routes through the host.
    pub fn set_coop_guest(&mut self, guest: bool) {
        if self.coop_guest && !guest {
            // The guest mirrors every rear seat, including NPCs. None of
            // those assignments belongs to the world we now simulate.
            self.pillion.clear();
            self.passenger_generations.clear();
        }
        self.coop_guest = guest;
        if !guest {
            self.guest_bike_toggle = None;
            self.guest_driver_speed = None;
            self.guest_controls = default();
            if self.host_pillion.is_none() {
                self.set_local_pillion(None, None);
            }
        }
    }

    /// Take a pending guest Activate toggle on a motorcycle root.
    pub fn take_guest_bike_toggle(&mut self) -> Option<Entity> {
        self.guest_bike_toggle.take()
    }

    /// Update the local player's pillion state & rendered `RidePose` (used for co-op guests).
    pub fn set_local_pillion(&mut self, root: Option<Entity>, pose: Option<RidePose>) {
        if root != self.local_pillion {
            // A new bike has no touchdown yet. If the seat vanished before the
            // wheels came down, the last flight's touchdown is no substitute.
            if root.is_some() || self.guest_airborne {
                self.landing_fall = 0.0;
            }
            self.guest_foot = default();
            self.guest_controls = default();
            self.guest_wheels = default();
            self.guest_airborne = false;
            self.guest_fall = None;
            self.guest_height = None;
        }
        self.guest_driver_speed = None;
        self.local_pillion = root;
        self.local_pillion_pose = if root.is_some() { pose } else { None };
        if root.is_none() {
            self.pillion_driver = None;
        }
    }

    /// Who drives the bike the local player sits behind.
    pub fn set_pillion_driver(&mut self, actor: Option<u32>) {
        self.pillion_driver = actor;
    }

    /// Behind another's bike, hands free: not driving it, this game's own or a guest's.
    pub fn riding_pillion(&self) -> bool {
        self.mounted.is_none() && self.local_pillion.is_some() && self.guest_driver_speed.is_none()
    }

    /// The bike's physics body and its driver, while [`Self::riding_pillion`].
    pub fn pillion_company(&self) -> Option<(Option<u32>, Option<u32>)> {
        let root = self.local_pillion.filter(|_| self.riding_pillion())?;
        Some((self.chassis.get(&root).copied(), self.pillion_driver))
    }

    /// Whether the local player is currently seated on a motorcycle's pillion seat.
    pub fn local_pillion_root(&self) -> Option<Entity> {
        self.local_pillion
    }

    pub fn surface(&self) -> Option<&BikeSurface> {
        self.mounted
            .as_ref()
            .filter(|_| self.enabled)
            .and_then(|m| m.surface.as_ref())
    }

    /// The player was thrown from another vehicle: the knockdown just started falls as after a crash.
    pub fn throw_rider(&mut self, crash: RideCrash) {
        self.pending_crash = Some(crash);
    }

    pub fn take_crash(&mut self) -> Option<RideCrash> {
        self.pending_crash.take()
    }

    pub(crate) fn remote_hit_response(&mut self, root: Entity, generation: u32, keep: f32, jolt: f32) {
        let Some(r) = self.remote_bikes.get_mut(&root).filter(|r| r.generation == generation) else { return };
        if keep.is_finite() {
            r.speed *= keep.clamp(0.35, 1.0);
        }
        if jolt.is_finite() && jolt > 0.0 {
            let j = jolt.min(1.0);
            if let Some(s) = self.parked.get_mut(&root) {
                s.pitch_rate = (s.pitch_rate + j * 1.4).clamp(-3.5, 3.5);
                s.vz = (s.vz + j * 45.0).clamp(-300.0, 180.0);
            }
            let side = if r.bank.angle.abs() > 1e-3 { r.bank.angle.signum() } else { 1.0 };
            r.bank.velocity = (r.bank.velocity + j * 0.45 * side).clamp(-3.0, 3.0);
        }
    }

    /// Apply momentum exchange and a small suspension/pitch jolt when the motorcycle hits an actor.
    pub(crate) fn apply_bike_hit_response(&mut self, speed_retention: f32, jolt_intensity: f32) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        if speed_retention.is_finite() {
            m.speed *= speed_retention.clamp(0.35, 1.0);
        }
        if jolt_intensity.is_finite() && jolt_intensity > 0.0 {
            let jolt = jolt_intensity.clamp(0.0, 1.0);
            m.pitch_rate = (m.pitch_rate + jolt * 1.4).clamp(-3.5, 3.5);
            m.suspension.vz = (m.suspension.vz + jolt * 45.0).clamp(-300.0, 180.0);
            let side = if m.bank.angle.abs() > 1e-3 {
                m.bank.angle.signum()
            } else {
                1.0
            };
            m.bank.velocity = (m.bank.velocity + jolt * 0.45 * side).clamp(-3.0, 3.0);
        }
    }

    pub(crate) fn toggle(&mut self, commands: &mut Commands) -> bool {
        self.enabled = !self.enabled;
        self.explicitly_disabled = !self.enabled;
        if self.enabled {
            commands.queue(|world: &mut World| {
                let _ = world.run_system_cached(sync_chassis);
            });
        } else {
            // Release even while the console pauses play and ride systems are gated off.
            commands.queue(|world: &mut World| {
                if let Err(err) = world.run_system_cached(release) {
                    warn!("mod ride: failed to release player: {err:?}");
                }
            });
        }
        self.enabled
    }
}

impl Mount {
    /// The yaw of the bike as this frame draws it.
    fn drawn_yaw(&self) -> f32 {
        let before = self.before_step.map_or(self.yaw, |b| b.0);
        self.draw_alpha.map_or(self.yaw, |a| self.yaw - (1.0 - a) * wrap_angle(self.yaw - before))
    }

    /// The lean the bike shows: `pose.lean`, or on the way up from where it lay. The ride itself
    /// (springs, crashes, the camera) goes by `pose.lean`.
    fn shown_lean(&self) -> f32 {
        match self.stand.as_ref().filter(|s| s.lying()) {
            Some(rise) => rise.from + (self.pose.lean - rise.from) * rise.share(),
            None => self.pose.lean,
        }
    }

    fn drawn_lean(&self) -> f32 {
        self.draw_lean.unwrap_or(self.pose.lean)
    }

    /// How far the rider's eye has sunk past the bike, as this frame draws it.
    fn drawn_sink(&self) -> f32 {
        let now = self.give[1][0] - self.give[0][0];
        self.draw_alpha.map_or(now, |a| self.give_before + (now - self.give_before) * a)
    }

    /// The pitch of the bike as this frame draws it. Not wrapped: in the air it counts turns.
    fn drawn_pitch(&self) -> f32 {
        let now = self.suspension.pitch;
        match (self.before_step, self.draw_alpha) {
            (Some(before), Some(alpha)) => before.2 + (now - before.2) * alpha,
            _ => now,
        }
    }

    /// How far the first-person view tips with a stoppie or a wheelie: hardly for a little lift,
    /// then with the bike. Only under a mod's own handling, which holds a wheel up long and high.
    fn stunt_tip(&self) -> f32 {
        if self.suspension.handling.lift <= 0.0 {
            return 0.0;
        }
        let lift = wrap_angle(self.drawn_pitch() - self.suspension.grade);
        let felt = if lift > 0.0 { FP_TILT_UP } else { FP_TILT_DOWN };
        lift - felt * (lift / felt).tanh()
    }
}

// The first-person view in the air eases after the bike's pitch and, once it has caught up,
// never trails it by more than this.
const FP_AIR_MAX_LAG: f32 = 4.0_f32.to_radians();

/// One frame of the first-person view following a flying bike. `limit` is how far it may trail,
/// zero on the ground: a view that starts level catches up smoothly and then stays close.
fn follow_air_pitch(view: f32, limit: &mut f32, pitch: f32, dt: f32) -> f32 {
    // Whole turns do not count: the view never sweeps back through one.
    let view = pitch - wrap_angle(pitch - view);
    if *limit == 0.0 {
        *limit = (pitch - view).abs();
    }
    let most = limit.max(FP_AIR_MAX_LAG);
    let k = 1.0 - (-dt / CHASE_AIR_PITCH_TAU).exp();
    let next = (view + (pitch - view) * k).clamp(pitch - most, pitch + most);
    *limit = (pitch - next).abs().max(FP_AIR_MAX_LAG);
    next
}

// [design] The view stays with a landed bike this long, then comes level.
const LAND_HOLD: f32 = 0.2;
const LAND_LEVEL_TAU: f32 = 0.35;
// [design] What the view lacked of the bike's pitch at touchdown is let go this fast.
const LAND_REST_TAU: f32 = 0.1;

/// The first-person view's pitch once a flight has ended. It turns with the bike through the landing, so the handlebars
/// stay where they are in the picture, and comes level only afterwards.
#[derive(Clone, Copy, Debug)]
struct Landing {
    /// How much of the bike's pitch the view had taken up in the air (a short hop, little).
    share: f32,
    rest: f32,
    since: f32,
}

impl Landing {
    fn after(view: f32, pitch: f32) -> Self {
        let pitch = wrap_angle(pitch);
        // Whole turns do not count.
        let view = pitch + wrap_angle(view - pitch);
        let share = if pitch.abs() > 1e-3 { (view / pitch).clamp(0.0, 1.0) } else { 1.0 };
        Self {
            share,
            rest: view - share * pitch,
            since: 0.0,
        }
    }

    /// The view this picture, `bike` being the pitch the bike is drawn at.
    fn pitch(&mut self, bike: f32, dt: f32) -> f32 {
        self.since += dt;
        let level = (-(self.since - LAND_HOLD).max(0.0) / LAND_LEVEL_TAU).exp();
        level * self.share * wrap_angle(bike) + self.rest * (-self.since / LAND_REST_TAU).exp()
    }

    fn over(&self) -> bool {
        self.since > LAND_HOLD + 8.0 * LAND_LEVEL_TAU
    }
}

/// The share of damping a landing at `fall_speed` takes off, of the `asked` share. [design] Nothing below 300 u/s of
/// fall, all of it from 1000.
fn landing_bounce(asked: f32, fall_speed: f32) -> f32 {
    asked * ((fall_speed - 300.0) / 700.0).clamp(0.0, 1.0)
}

// [design] A landing's give, over the springs' few centimetres: the bike's, then the rider's weight, each down and back
// once. [units down at the bottom, rad/s]: the bottom comes 1/(rad/s) after the touch.
const GIVE: [[f32; 2]; 2] = [[2.0, 26.0], [7.0, 8.0]];

/// The bike's and the rider's give, each [units down, units a second], as a landing at `fall_speed` sets them off.
fn land_give(give: [[f32; 2]; 2], fall_speed: f32) -> [[f32; 2]; 2] {
    let weight = ((fall_speed - 150.0) / 500.0).clamp(0.0, 1.0);
    std::array::from_fn(|i| {
        let [[deep, quick], [x, v]] = [GIVE[i], give[i]];
        [x, v.max(deep * quick * std::f32::consts::E * weight)]
    })
}

/// The gives `dt` on: critically damped springs, the same at any step.
fn give_step(give: [[f32; 2]; 2], dt: f32) -> [[f32; 2]; 2] {
    std::array::from_fn(|i| {
        let (quick, [x, v]) = (GIVE[i][1], give[i]);
        let (pull, fade) = (v + quick * x, (-quick * dt).exp());
        [(x + pull * dt) * fade, (v - quick * pull * dt) * fade]
    })
}

/// A bike root's transforms around the last physics step, and the one this frame drew.
#[derive(Component)]
struct DrawnSteps {
    prev: Transform,
    cur: Transform,
    shown: Transform,
}

/// A step's move longer than this (game units: five metres) is a teleport, drawn where it lands.
const DRAWN_JUMP: f32 = 5.0 * UNITS_PER_M;

/// A bike's wheel or handlebar node, drawn between steps as its root is.
#[derive(Component)]
struct BikePart(&'static str);

/// What is drawn between steps: bikes and their moving parts.
type BetweenSteps = Or<(With<RideMesh>, With<BikePart>)>;
type StepRows<'a> = (Entity, &'a mut Transform, Option<&'a mut DrawnSteps>, Option<&'a BikePart>);

/// Before a physics step: put each bike back on its last step's transform.
fn restore_step_pose(mut ride: ResMut<RideToggle>, mut roots: Query<(&mut Transform, &mut DrawnSteps), BetweenSteps>) {
    for (mut tf, mut d) in &mut roots {
        if *tf != d.shown {
            d.cur = *tf;
        } else if *tf != d.cur {
            *tf = d.cur;
        }
        d.shown = d.cur;
        d.prev = d.cur;
    }
    if let Some(m) = &mut ride.bypass_change_detection().mounted {
        m.before_step = Some((m.yaw, m.pose.lean, m.suspension.pitch));
        m.give_before = m.give[1][0] - m.give[0][0];
        m.draw_alpha = None;
        m.draw_lean = None;
        m.draw_shift = Vec3::ZERO;
    }
}

/// After a physics step: keep where it put each bike.
fn keep_step_pose(mut roots: Query<(&Transform, &mut DrawnSteps), BetweenSteps>) {
    for (tf, mut d) in &mut roots {
        d.cur = *tf;
        d.shown = *tf;
    }
}

/// Each frame: draw every bike between its last two steps, so a display faster than the physics
/// rate shows a new pose every frame. The rider, the camera and the player follow the drawn root.
fn draw_between_steps(
    time: Res<Time<Fixed>>,
    frame: Option<Res<bevy::diagnostic::FrameCount>>,
    mut commands: Commands,
    mut ride: ResMut<RideToggle>,
    mut roots: Query<StepRows<'static>, BetweenSteps>,
) {
    let alpha = time.overstep_fraction().clamp(0.0, 1.0);
    let (smooth, traced) = crate::tick_interp::part_flags();
    let mounted_root = ride.mounted.as_ref().map(|m| m.root);
    let mut shift = Vec3::ZERO;
    for (entity, mut tf, drawn, part) in &mut roots {
        let Some(mut d) = drawn else {
            commands.entity(entity).try_insert(DrawnSteps { prev: *tf, cur: *tf, shown: *tf });
            continue;
        };
        // Moved by something other than a step since the last frame: that is where it is.
        if *tf != d.shown {
            d.prev = *tf;
            d.cur = *tf;
        }
        let drawn = if d.prev.translation.distance(d.cur.translation) > DRAWN_JUMP || (part.is_some() && !smooth) {
            d.cur
        } else {
            let spun = d.prev.rotation.angle_between(d.cur.rotation) > crate::tick_interp::SPIN_LIMIT;
            Transform {
                translation: d.prev.translation.lerp(d.cur.translation, alpha),
                rotation: if spun { d.cur.rotation } else { d.prev.rotation.slerp(d.cur.rotation, alpha) },
                scale: d.cur.scale,
            }
        };
        if let (Some(BikePart(name)), true) = (part, traced) {
            let clock = time.elapsed_secs_f64() / time.timestep().as_secs_f64() - 1.0 + f64::from(alpha);
            info!("part-trace frame={} time={clock:.4} token=0 part={name} w_pos={:.4?} w_rot={:.5?} d_pos={:.4?} d_rot={:.5?}",
                frame.as_deref().map_or(0, |f| f.0), d.cur.translation.to_array(), d.cur.rotation.to_array(),
                drawn.translation.to_array(), drawn.rotation.to_array());
        }
        if mounted_root == Some(entity) {
            shift = Vec3::from_array(space::to_game(drawn.translation))
                - Vec3::from_array(space::to_game(d.cur.translation));
        }
        if *tf != drawn {
            *tf = drawn;
        }
        d.shown = drawn;
    }
    if let Some(m) = &mut ride.bypass_change_detection().mounted {
        m.draw_alpha = Some(alpha);
        let lean = m.before_step.map_or(m.pose.lean, |b| b.1);
        m.draw_lean = Some(lean + (m.pose.lean - lean) * alpha);
        m.draw_shift = shift;
    }
}

fn enabled(ride: Res<RideToggle>) -> bool {
    ride.enabled
}

// FixedUpdate can run before the next input pass, or not at all before
// the guest sends another sample. Clear both local caches in either case.
// A remote driver has their own controls, even with the host on the back.
fn release_menu_controls(state: Res<State<PlayState>>, mut ride: ResMut<RideToggle>) {
    if *state.get() != PlayState::Playing {
        ride.guest_controls = default();
        if let Some(m) = &mut ride.mounted {
            m.controls = default();
        }
    }
}

pub struct CodemodRidePlugin;

/// Where a bike takes the prompt and the press that gets the player on or off.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RideActivate;

impl Plugin for CodemodRidePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RideToggle>()
            .add_systems(PostUpdate, (
                force_driver_exit.run_if(resource_exists::<PlayerControl>).run_if(resource_exists::<PlayerSeat>),
                sync_ride_state,
            ).chain())
            .add_systems(
                RunFixedMainLoop,
                draw_between_steps
                    .in_set(RunFixedMainLoopSystems::AfterFixedMainLoop)
                    .run_if(crate::coop_hold::world_steps),
            )
            .add_systems(
                FixedUpdate,
                (
                    release_menu_controls,
                    restore_step_pose,
                    register_parked,
                    (step_parked, step_downed, knock_off.run_if(resource_exists::<PlayerControl>), drive, sync_chassis)
                        .chain()
                        .run_if(enabled),
                    tell_combat,
                    keep_step_pose,
                )
                    .chain()
                    .run_if(crate::coop_hold::world_steps),
            )
            .add_systems(
                Update,
                (
                    release_menu_controls.in_set(PlaySet::Input),
                    read_controls
                        .run_if(in_state(PlayState::Playing))
                        .in_set(PlaySet::Input)
                        .before(crate::player::read_input),
                    sync_seat
                        .in_set(PlaySet::Input)
                        .after(crate::player::mouse_look)
                        .after(crate::codemod_p2d::pre_physics_vehicles),
                    log_crash_separation.after(PlaySet::Physics),
                    animate_stand.after(PlaySet::Physics),
                    activate
                        .pipe(consume_activate)
                        .run_if(in_state(PlayState::Playing))
                        .in_set(PlaySet::Activation)
                        .in_set(RideActivate)
                        .after(crate::activate::find_target)
                        .before(crate::quick_loot::follow),
                )
                    .run_if(enabled)
                    .run_if(crate::coop_hold::world_steps),
            );
    }
}

// A persistent mesh can change its handle, asset or spawn order on reload.
// For unbound copies use the same entity ordering as passenger replication.
fn ride_power_key(
    root: Entity,
    bridge: &crate::codemod_p2d::Phase2dBridge,
    tokens: &Query<&crate::vehicle_custom::VehicleHandleToken>,
    assets: &Query<(Entity, &VehicleAssetName), With<RideMesh>>,
) -> Option<String> {
    if let Some(key) = tokens.get(root).ok().and_then(|t| bridge.bound_ride_key(t.0)) {
        return Some(key);
    }
    let (_, asset) = assets.get(root).ok()?;
    let ordinal = assets.iter().filter(|(e, name)| *e < root && name.0 == asset.0).count();
    Some(if ordinal == 0 { asset.0.clone() } else { format!("{}#{ordinal}", asset.0) })
}

fn force_driver_exit(
    mut ride: ResMut<RideToggle>,
    mut rider: Rider,
    tokens: Query<&crate::vehicle_custom::VehicleHandleToken>,
) {
    let Some(root) = ride.mounted_root() else { return };
    let Some(bridge) = rider.vehicles.as_deref().cloned() else { return };
    let Ok(token) = tokens.get(root) else { return };
    let generation = ride.driver_generation;
    let actor = FormId::PLAYER_REF.0;
    if bridge.mesh_exit_requested(actor, token.0, generation) {
        rider.dismount(&mut ride);
        bridge.confirm_mesh_exit(actor, generation);
    }
}

// Publish even when riding is disabled so dismounts clear the previous frame.
fn sync_ride_state(
    ride: Res<RideToggle>,
    owners: Query<&RideOwner>,
    tokens: Query<&crate::vehicle_custom::VehicleHandleToken>,
    assets: Query<(Entity, &VehicleAssetName), With<RideMesh>>,
    bridge: Option<Res<crate::codemod_p2d::Phase2dBridge>>,
    script: Option<ResMut<ScriptState>>,
) {
    let Some(bridge) = bridge else { return };
    // With the state below, so that a mod that sees the wheels down reads that landing.
    if let Some(rt) = script.map(ResMut::into_inner).and_then(|s| s.rt.as_mut()) {
        rt.game.gaps.ride_landing_speed = ride.landing_speed();
    }
    let snapshot = ride.mounted.as_ref().filter(|_| ride.enabled).map(|bike| {
        fnv_codemod::phase2d::RideStateSnapshot {
            wheels: bike.contacts,
            motion: fnv_codemod::phase2d::RideMotion {
                generation: ride.driver_generation,
                signed_speed: bike.speed,
                vertical_speed: bike.suspension.vz,
                bank: bike.pose.lean,
                pitch: bike.suspension.pitch,
                compression: bike.suspension.comp,
                seat: bike.pose.rider.to_array(),
                seat_rotation: bike.pose.bike_frame.to_array(),
                eye: bike.pose.eye.to_array(),
                view: None,
            },
            speed_kmh: bike.speed.abs() / UNITS_PER_M * 3.6,
            throttle: bike.controls.gas.clamp(0.0, 1.0),
            brake: bike.controls.brake.clamp(0.0, 1.0),
            airborne: bike.suspension.airborne(),
            asset: assets.get(bike.root).map_or_else(|_| String::new(), |(_, a)| a.0.clone()),
            power_key: ride_power_key(bike.root, &bridge, &tokens, &assets)
                .unwrap_or_default(),
        }
    }).or_else(|| {
        let signed_kmh = ride.guest_driver_speed?;
        let root = ride.local_pillion?;
        let pose = ride.local_pillion_pose.unwrap_or_default();
        let (_, asset) = assets.get(root).ok()?;
        let (_, pitch, bank) = bike_angles(bike_rotation_from_frame(pose.bike_frame));
        Some(fnv_codemod::phase2d::RideStateSnapshot {
            // Use the replicated seat frame for the host-simulated ride.
            wheels: ride.guest_wheels,
            motion: fnv_codemod::phase2d::RideMotion {
                signed_speed: signed_kmh / 3.6 * UNITS_PER_M,
                bank,
                pitch,
                seat: pose.rider.to_array(),
                seat_rotation: pose.bike_frame.to_array(),
                eye: pose.eye.to_array(),
                ..Default::default()
            },
            speed_kmh: signed_kmh.abs(),
            throttle: ride.guest_controls.gas,
            brake: ride.guest_controls.brake,
            airborne: ride.guest_airborne,
            asset: asset.0.clone(),
            power_key: ride_power_key(root, &bridge, &tokens, &assets).unwrap_or_default(),
        })
    });
    bridge.set_ride_state(snapshot);
    let mut seats = std::collections::BTreeMap::new();
    let mut record = |root, actor, generation| {
        let (Ok(owner), Ok(raw)) = (owners.get(root), tokens.get(root)) else { return };
        let Some(token) = fnv_codemod::owned_handles::HandleToken::new(raw.0) else { return };
        seats.insert(actor, (owner.0.clone(), fnv_codemod::phase2d::MeshMount {
            actor, token, generation, persist_key: bridge.bound_ride_key(raw.0),
        }));
    };
    if let Some(root) = ride.mounted_root() {
        record(root, FormId::PLAYER_REF.0, ride.driver_generation);
    }
    let mut steps = std::collections::BTreeMap::new();
    for (&root, driver) in &ride.remote_bikes {
        record(root, driver.actor, driver.generation);
        let Some(s) = ride.parked.get(&root) else { continue };
        let Some(token) = tokens.get(root).ok().and_then(|t| fnv_codemod::owned_handles::HandleToken::new(t.0)) else { continue };
        let held = driver.age > 0.4 || driver.stand.as_ref().is_some_and(Settle::lying);
        steps.insert(
            token,
            fnv_codemod::phase2d::RemoteRideStep {
                generation: driver.generation,
                waiting: driver.waiting_for_road
                    || driver.gate_wait.is_some()
                    || bridge.bike_crossing(root),
                speed_kmh: driver.speed.abs() / UNITS_PER_M * 3.6,
                gas: if held {
                    0.
                } else {
                    driver.controls.gas.clamp(0., 1.)
                },
                airborne: s.airborne(),
                pitch: s.pitch,
                bank: driver.lean,
                power_key: ride_power_key(root, &bridge, &tokens, &assets).unwrap_or_default(),
            },
        );
    }
    bridge.set_remote_steps(steps);
    for (&root, &actor) in &ride.pillion {
        if let Some(generation) = ride.passenger_generation(root) {
            record(root, actor, generation);
        }
    }
    bridge.sync_mesh_mounts(seats);
}

fn read_controls(input: ControlInput, mut ride: ResMut<RideToggle>, mut seat: ResMut<PlayerSeat>) {
    let burns = ride.handling.burn > 0.0;
    let own_keys = ride.handling.lift > 0.0;
    if ride.host_pillion.is_some() && seat.hold.is_some() && seat.on.is_none() {
        seat.game = true;
        return;
    }
    if ride.coop_guest && ride.local_pillion.is_some() {
        let controls = RideControls::read(&input);
        let controls = if own_keys { controls.with_own_keys(&input, ride.guest_airborne) } else { controls };
        ride.guest_controls = if burns { controls.with_both_pedals(&input) } else { controls };
        if let Some(kmh) = ride.guest_driver_speed.filter(|_| ride.leaving) {
            ride.guest_controls = ride.guest_controls.to_a_stop(kmh);
        }
    }
    let leaving = ride.leaving;
    let Some(m) = ride.mounted.as_mut() else {
        return;
    };
    if seat.hold.is_none() || seat.on.is_some() {
        return;
    }
    // The furniture games publish this flag afresh each frame.
    seat.game = true;
    let controls = RideControls::read(&input);
    let airborne = m.suspension.airborne();
    let controls = if own_keys { controls.with_own_keys(&input, airborne) } else { controls };
    m.controls = if burns { controls.with_both_pedals(&input) } else { controls };
    if leaving {
        m.controls = m.controls.to_a_stop(m.speed);
    }
}

fn control_analog(input: &ControlInput, c: Control) -> f32 {
    if input.suppressed() || input.held(c) {
        return 0.0;
    }
    if input.controller() {
        let mut value = 0.0_f32;
        if let Some(crate::pad::PadInput::Button(
            b @ (GamepadButton::LeftTrigger2 | GamepadButton::RightTrigger2),
        )) = input.bindings.pad(c)
        {
            let raw = input
                .pads
                .iter()
                .filter_map(|g| g.get(b))
                .fold(0.0_f32, f32::max)
                .clamp(0.0, 1.0);
            if raw > 0.02 {
                value = raw;
            }
        }
        if value == 0.0 && input.pressed(c) {
            value = 1.0;
        }
        if crate::bindings::keys_with_pad() && input.physical_pressed(c) {
            value = 1.0;
        }
        return value;
    }
    if input.pressed(c) {
        1.0
    } else {
        0.0
    }
}

impl RideControls {
    fn limited(mut self, speed: f32, limit: f32) -> Self {
        // At negative speed gas is the brake. At rest the brake can engage reverse.
        if speed >= 0.0 {
            self.gas *= limit;
        }
        if speed <= 0.0 {
            self.brake *= limit;
        }
        self
    }

    /// A code mod holds the bike (`consume-control("ride")`): nothing the rider does reaches it
    /// and it stands on its handbrake. The foot brake stays off, it would start to reverse.
    const HELD: Self = Self { gas: 0.0, brake: 0.0, steer: 0.0, weight_shift: 0.0, handbrake: true };

    fn read(input: &ControlInput) -> Self {
        if input.ride_held_by_mod() {
            return Self::HELD;
        }
        let (right, forward) = movement_axes(input);
        let gas_trigger = control_analog(input, Control::Use);
        let brake_trigger = control_analog(input, Control::Block);
        // Shared vehicle controls: gas = forward/RT, brake/reverse = back/LT, handbrake = Space/RB.
        // Holding mouse attack/block keeps W/S as pure weight shift for keyboard wheelies/stoppies.
        let triggers_active = gas_trigger > 0.0 || brake_trigger > 0.0 || input.controller();
        let gas = if triggers_active {
            gas_trigger
        } else {
            forward.max(0.0)
        };
        let brake = if triggers_active {
            brake_trigger
        } else {
            (-forward).max(0.0)
        };
        let handbrake = !input.suppressed()
            && (input.keys.pressed(KeyCode::Space)
                || (input.controller()
                    && input
                        .pads
                        .iter()
                        .any(|g| g.pressed(GamepadButton::RightTrigger))));
        Self {
            gas,
            brake,
            // Positive game Z rotation turns +X left.
            steer: (-right).clamp(-1.0, 1.0),
            weight_shift: forward.clamp(-1.0, 1.0),
            handbrake,
        }
    }

    /// The driver is getting off ([`RideToggle::leaving`]): the bike brakes, whatever the pedals
    /// say, and is still steered. Short of a stoppie; backwards the gas is the brake.
    fn to_a_stop(self, speed: f32) -> Self {
        let (gas, brake) = if speed > 0.0 { (0.0, 0.6) } else if speed < 0.0 { (0.6, 0.0) } else { (0.0, 0.0) };
        Self { gas, brake, weight_shift: 0.0, handbrake: false, ..self }
    }

    /// With a burnout to be had, W and S held together are both pedals; on the movement axis the
    /// two keys cancel. A controller's triggers already give both.
    fn with_both_pedals(mut self, input: &ControlInput) -> Self {
        if !input.ride_held_by_mod()
            && !input.controller()
            && input.digital_movement_for_mods(Control::Forward)
            && input.digital_movement_for_mods(Control::Back)
        {
            self.gas = 1.0;
            self.brake = 1.0;
        }
        self
    }

    /// Under a mod's own handling W and S are throttle and brake only on the ground, so that keys
    /// can ask for a wheel: Run leans back, Sneak leans forward. In the air W and S still pitch the
    /// bike, unless Run or Sneak is held. A controller, or the mouse buttons driving, leaves the
    /// weight as it was.
    fn with_own_keys(mut self, input: &ControlInput, airborne: bool) -> Self {
        let held = |c| control_analog(input, c) > 0.0;
        if input.ride_held_by_mod() || input.controller() || held(Control::Use) || held(Control::Block) {
            return self;
        }
        self.weight_shift = if held(Control::Run) {
            -1.0
        } else if held(Control::CrouchSneak) {
            1.0
        } else if airborne {
            self.weight_shift
        } else if self.brake > 0.0 {
            -1.0
        } else {
            0.0
        };
        self
    }
}

#[derive(Default, Clone, Copy, Debug)]
struct DriveAssist {
    brake_stop_hold: f32,
    brake_was_held: bool,
    since_brake_release: f32,
    gas_was_held: bool,
    clutch_pop_timer: f32,
}

impl DriveAssist {
    fn step(&mut self, speed: f32, controls: RideControls, dt: f32) -> (bool, bool) {
        let dt = dt.clamp(0.0, MAX_DT);
        // Reverse: brake held while stopped, then held > 0.6 s rolls back slowly.
        let reversing = if speed < 0.0 && controls.brake > 0.0 && controls.gas == 0.0 {
            true
        } else if speed <= 0.0 && controls.brake > 0.0 && controls.gas == 0.0 {
            self.brake_stop_hold += dt;
            self.brake_stop_hold > REVERSE_HOLD_TIME
        } else {
            self.brake_stop_hold = 0.0;
            false
        };
        // Clutch pop: throttle pressed within 0.2 s of releasing brake.
        let brake_down = controls.brake > 0.25;
        let gas_down = controls.gas > 0.25;
        if brake_down {
            self.brake_was_held = true;
            self.since_brake_release = 0.0;
            self.clutch_pop_timer = 0.0;
        } else if self.brake_was_held {
            self.since_brake_release += dt;
            if self.since_brake_release > CLUTCH_POP_WINDOW {
                self.brake_was_held = false;
            }
        }
        if gas_down
            && !self.gas_was_held
            && !brake_down
            && self.brake_was_held
            && self.since_brake_release <= CLUTCH_POP_WINDOW
        {
            self.clutch_pop_timer = CLUTCH_POP_DURATION;
            self.brake_was_held = false;
        }
        self.gas_was_held = gas_down;
        if !gas_down {
            self.clutch_pop_timer = 0.0;
        } else if self.clutch_pop_timer > 0.0 {
            self.clutch_pop_timer = (self.clutch_pop_timer - dt).max(0.0);
        }
        (reversing, self.clutch_pop_timer > 0.0)
    }
}

fn next_speed_scaled(
    v: f32,
    gas: f32,
    brake: f32,
    reversing: bool,
    top: f32,
    accel_mult: f32,
    dt: f32,
) -> f32 {
    let gas = gas.clamp(0.0, 1.0);
    let brake = brake.clamp(0.0, 1.0);
    if v <= 0.0 && brake > 0.0 && gas == 0.0 {
        if reversing || v < 0.0 {
            return (v - brake * REVERSE_ACCEL * dt).max(-REVERSE_SPEED.min(top));
        }
        return 0.0;
    }
    if v < 0.0 {
        let decel = if gas > 0.0 {
            BRAKE_DECEL
        } else {
            COAST_DECEL
        };
        return (v + decel * dt).min(0.0);
    }
    let v = v.min(top);
    let a = if brake > 0.0 {
        -(COAST_DECEL + brake * (BRAKE_DECEL - COAST_DECEL))
    } else if gas > 0.0 {
        gas * ACCEL * accel_mult.max(0.1) * (1.0 - (v / top).powi(2))
    } else {
        -COAST_DECEL
    };
    (v + a * dt).clamp(0.0, top)
}

#[cfg(test)]
fn next_speed(v: f32, gas: f32, brake: f32, reversing: bool, top: f32, dt: f32) -> f32 {
    next_speed_scaled(v, gas, brake, reversing, top, 1.0, dt)
}

fn turn_rate(v: f32, top: f32) -> f32 {
    if v <= 0.0 {
        0.0
    } else {
        TURN_LOW + (TURN_HIGH - TURN_LOW) * (v / top).min(1.0)
    }
}

fn terrain_slip(slip: f32, steer: f32, speed: f32, top: f32, feel: RideFeel, dt: f32) -> f32 {
    if feel.terrain_slip_deg == 0.0 || steer == 0.0 || speed <= BANK_SPEED {
        return slip;
    }
    // Taper at the limiter. Leave larger collision and handbrake slides to tyre recovery.
    let limit = feel.terrain_slip_deg.to_radians();
    if slip.abs() > limit {
        return slip;
    }
    let gain = ((speed - BANK_SPEED) / BAR_SPEED).min(1.0)
        * (1.0 - 0.5 * (speed / top.max(1.0)).min(1.0).powi(2));
    let target = -steer.clamp(-1.0, 1.0) * limit * gain;
    slip + (target - slip) * (1.0 - (-8.0 * dt).exp())
}

fn wrap_angle(angle: f32) -> f32 {
    angle.sin().atan2(angle.cos())
}

fn airborne_motion(speed: f32, controls: RideControls, top: f32, dt: f32) -> (f32, f32) {
    (
        speed * dt,
        0.15 * controls.steer * turn_rate(speed.abs(), top) * dt,
    )
}

/// In the air the stick's stronger axis wins: pushing forward/back only pitches, and the
/// sideways part a thumb always adds does not roll the bike. A clear sideways push still steers.
fn air_steer_from_stick(steer: f32, weight_shift: f32) -> f32 {
    if steer.abs() < AIR_STEER_DEADZONE || steer.abs() < weight_shift.abs() {
        0.0
    } else {
        steer
    }
}

fn step_air_angles(yaw: &mut f32, yaw_rate: &mut f32, bank: &mut Bank, steer: f32, dt: f32) {
    let dt = dt.clamp(0.0, MAX_DT);
    let steer = steer.clamp(-1.0, 1.0);
    *yaw_rate = (*yaw_rate + steer * AIR_YAW_ACCEL * dt) * (-AIR_YAW_DAMPING * dt).exp();
    *yaw_rate = yaw_rate.clamp(-AIR_MAX_YAW_RATE, AIR_MAX_YAW_RATE);
    *yaw += *yaw_rate * dt;

    bank.velocity = (bank.velocity + steer * AIR_ROLL_ACCEL * dt) * (-AIR_ROLL_DAMPING * dt).exp();
    bank.velocity = bank.velocity.clamp(-AIR_MAX_ROLL_RATE, AIR_MAX_ROLL_RATE);
    bank.angle += bank.velocity * dt;
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct AirLanding {
    clean: bool,
    wheels_first: bool,
    /// The front is the end that is high.
    nose_up: bool,
    pitch_err: f32,
    lean_err: f32,
    yaw_err: f32,
}

fn evaluate_air_landing(
    yaw: f32,
    pitch: f32,
    lean: f32,
    flight_yaw: Option<f32>,
    speed: f32,
    ground_normal: Vec3,
) -> AirLanding {
    let frame = bike_frame_from_rotation(bike_rotation(yaw, pitch, lean));
    let bike_right = frame * Vec3::X;
    let bike_forward = frame * Vec3::Y;
    let bike_up = frame * Vec3::Z;
    let n = ground_normal.try_normalize().unwrap_or(Vec3::Z);
    let n_right = n.dot(bike_right);
    let n_fwd = n.dot(bike_forward);
    let n_up = n.dot(bike_up);
    let wheels_first = n_up > 0.0;
    let pitch_err = n_fwd.atan2(n_up).abs();
    let lean_err = n_right.atan2(n_up.hypot(n_fwd).copysign(n_up)).abs();
    let yaw_err = if speed.abs() >= AIR_LAND_YAW_MIN_SPEED {
        flight_yaw.map_or(0.0, |fy| wrap_angle(yaw - fy).abs())
    } else {
        0.0
    };
    let nose_up = n_fwd > 0.0;
    let clean = wheels_first
        && pitch_err <= AIR_LAND_MAX_PITCH
        && lean_err <= AIR_LAND_MAX_LEAN
        && yaw_err <= AIR_LAND_MAX_YAW;
    AirLanding {
        clean,
        wheels_first,
        nose_up,
        pitch_err,
        lean_err,
        yaw_err,
    }
}

fn ride_limits(
    root: Entity,
    bridge: Option<&crate::codemod_p2d::Phase2dBridge>,
    tokens: &Query<&crate::vehicle_custom::VehicleHandleToken>,
) -> Option<CrashTolerance> {
    bridge?.crash_tolerance(tokens.get(root).ok()?.0)
}

/// Whether a touchdown at `fall` throws the rider, on the own bike and on a friend's: above the
/// mod's fall limit always, however the bike comes down; below it by the angle its handling allows,
/// and not at all without one. With neither, by the engine's own rules.
fn landing_crash(landing: &AirLanding, fall: f32, handling: &RideHandling, limits: Option<CrashTolerance>) -> bool {
    if limits.is_some_and(|t| fall > t.max_land_fall_speed) {
        return true;
    }
    if handling.land > 0.0 {
        return handled_landing(landing, handling.land, handling.fall);
    }
    limits.is_none() && landing_throws_rider(landing, fall)
}

/// A touchdown under `SetRideHandling`: wheels down within `most` radians of the ground holds,
/// up to the mod's fall limit ([`landing_crash`]). Coming down on the rear wheel with the front high is only setting the front
/// down, and holds up to `up`, the angle a wheelie may reach.
fn handled_landing(landing: &AirLanding, most: f32, up: f32) -> bool {
    !landing.wheels_first
        || landing.pitch_err > if landing.nose_up { most.max(up) } else { most }
        || landing.lean_err > most
        || landing.yaw_err > most + 10_f32.to_radians()
}

// Compare the bike's up axis with world up. Combined pitch and roll can cancel.
fn tuned_flip(pitch: f32, lean: f32, t: CrashTolerance) -> Option<FlipKind> {
    (pitch.cos() * lean.cos() <= t.flip_angle.to_radians().cos()).then_some(
        if wrap_angle(pitch) < 0.0 { FlipKind::Stoppie } else { FlipKind::Wheelie },
    )
}

// The swept velocity is horizontal. The sweep already projects onto each wall
// normal and discounts slopes. Require enough of the approach speed into the wall.
fn tuned_impact(normal: f32, incoming: f32, t: CrashTolerance) -> Option<f32> {
    (normal > 0.0 && normal >= t.min_impact_speed
        && normal >= incoming * t.head_on_angle.to_radians().cos())
        .then_some(normal)
}

/// Whether an air landing throws the rider. Real jumps need a clean landing; a small hop
/// (soft vertical impact) only throws the rider if the bike lands far off its wheels.
fn landing_throws_rider(landing: &AirLanding, fall_speed: f32) -> bool {
    if landing.clean {
        return fall_speed > CLEAN_LAND_MAX_FALL;
    }
    if fall_speed > CRASH_FALL_SPEED {
        return true;
    }
    let small_hop = fall_speed < SMALL_HOP_FALL_SPEED;
    let absorbed = small_hop
        && landing.wheels_first
        && landing.pitch_err <= SMALL_HOP_MAX_PITCH
        && landing.lean_err <= SMALL_HOP_MAX_LEAN
        && landing.yaw_err <= AIR_LAND_MAX_YAW;
    !absorbed
}

// [design] Critically damped, 95% of a step in 0.25 seconds.
const BANK_TIME: f32 = 0.25;
const BANK_LIMIT: f32 = 40_f32.to_radians();
/// The most lean a mod may ask for (`SetRideHandling`); a bike on the ground falls at its own `fall` angle.
const BANK_LIMIT_MOST: f32 = 55_f32.to_radians();

/// How a mod asks its bikes to handle (`SetRideHandling`). A 0 leaves that part as the engine has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RideHandling {
    /// Share of the engine's drive acceleration, held nearly flat up to the top speed.
    accel: f32,
    /// The most sideways g a turn takes, and the speed (units a second) from which all of it is there.
    turn_g: f32,
    turn_speed: f32,
    /// Radians off the road, in a wheelie or a stoppie, that throw the rider. Never in the air.
    fall: f32,
    /// Radians a second a held wheelie comes up. Above 0 a wheel only lifts on purpose.
    lift: f32,
    /// Share of the air controls and spin. Above 1 it is the flip that turns faster: `step_air_angles`
    /// keeps its own most sideways.
    air: f32,
    /// Radians off the ground a touchdown survives.
    land: f32,
    /// Seconds the rear takes to let go under the handbrake; 0 lets go at once.
    slide: f32,
    /// Seconds it takes to grip again, with `slide` above 0.
    regrip: f32,
    /// Radians a second the rear swings round in a burnout; 0 has no burnout.
    burn: f32,
    /// The most the bike leans into a turn, radians.
    lean: f32,
    /// The handbrake's swing as a share of the engine's own.
    kick: f32,
}

/// The speed below which gas and brake held together spin the rear wheel instead of braking.
const BURN_BELOW: f32 = 680.0;
/// How fast the bike comes to a stand as the burnout digs in, units a second each second.
const BURN_STOP: f32 = 900.0;
/// How fast the swing takes up what is steered for, radians a second each second.
const BURN_RAMP: f32 = 8.0;
/// How fast the spinning rear tyre runs, units a second.
const BURN_SPIN: f32 = 1400.0;
/// How far down a pedal counts as held.
const BURN_PEDAL: f32 = 0.25;

/// A burnout: the front brake holds its wheel, the rear one spins and, steered, swings round it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Burnout {
    on: bool,
    /// Radians a second it is swinging round now.
    turn: f32,
}

impl Burnout {
    fn both_pedals(controls: RideControls) -> bool {
        controls.gas > BURN_PEDAL && controls.brake > BURN_PEDAL && !controls.handbrake
    }

    /// Whether it burns this step. Both pedals held at little speed start it, and it lasts while
    /// both stay held. Faster than that the brake alone works: the gas is taken off `controls`.
    fn held(&mut self, rate: f32, controls: &mut RideControls, speed: f32, grounded: bool) -> bool {
        let both = rate > 0.0 && grounded && Self::both_pedals(*controls);
        self.on = both && speed >= 0.0 && (self.on || speed < BURN_BELOW);
        if !self.on {
            self.turn = 0.0;
            if both {
                controls.gas = 0.0;
            }
        }
        self.on
    }

    /// One step: the speed dies and the bike turns about its front contact, `half` units ahead.
    fn step(&mut self, rate: f32, steer: f32, at: (&mut Vec3, &mut f32, &mut f32), half: f32, dt: f32) {
        let (pos, yaw, speed) = at;
        *speed = (*speed - BURN_STOP * dt).max(0.0);
        let want = steer.clamp(-1.0, 1.0) * rate;
        let before = self.turn;
        self.turn += (want - self.turn).clamp(-BURN_RAMP * dt, BURN_RAMP * dt);
        let front = *pos + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * half;
        // The middle of the step, so a slow frame swings as far as a quick one.
        *yaw += 0.5 * (before + self.turn) * dt;
        let ahead = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
        *pos = front - ahead * half + ahead * (*speed * dt);
    }
}

/// The rear wheel under a handbrake that takes hold over time: how far it has locked, 0..1, and swung
/// out to the side steered for, -1..1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Slide {
    lock: f32,
    swing: f32,
}

/// The speed from which the slide builds quicker, how much more speed until it is quickest, and the
/// share of its time that takes off.
const SLIDE_QUICK_FROM: f32 = 320.0;
const SLIDE_QUICK_SPAN: f32 = 800.0;
const SLIDE_QUICKER: f32 = 0.25;
/// Below the first speed a building slide hardly turns the bike; the second more has all of it.
const SLIDE_SLOW: f32 = 100.0;
const SLIDE_SLOW_SPAN: f32 = 220.0;

fn ease_in_out(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// `now` moved toward `want`: away from 0 over `out` seconds, back toward it over `back`.
fn slide_toward(now: f32, want: f32, out: f32, back: f32, dt: f32) -> f32 {
    let leaving = now != 0.0 && (now * want <= 0.0 || want.abs() < now.abs());
    let (goal, seconds) = if leaving {
        (if now * want > 0.0 { want } else { 0.0 }, back)
    } else {
        (want, out)
    };
    if seconds <= 0.0 {
        return goal;
    }
    now + (goal - now).clamp(-dt / seconds, dt / seconds)
}

impl Slide {
    /// Moves on by `dt` and gives how locked and how far swung out the rear is over that time.
    fn step(&mut self, held: bool, steer: f32, speed: f32, handling: RideHandling, dt: f32) -> (f32, f32) {
        let before = *self;
        let quick = ((speed - SLIDE_QUICK_FROM) / SLIDE_QUICK_SPAN).clamp(0.0, 1.0);
        let out = handling.slide * (1.0 - SLIDE_QUICKER * quick);
        let (lock, swing) = if held { (1.0, steer) } else { (0.0, 0.0) };
        self.lock = slide_toward(self.lock, lock, out, handling.regrip, dt);
        self.swing = slide_toward(self.swing, swing, out, handling.regrip, dt);
        // The middle of the step, so a slow frame slides as far as a quick one.
        let swung = 0.5 * (before.swing + self.swing);
        (ease_in_out(0.5 * (before.lock + self.lock)), ease_in_out(swung.abs()).copysign(swung))
    }

    /// Rear braking and yaw kick after the ground step, shared by both drivers.
    fn apply(&mut self, controls: RideControls, handling: RideHandling, speed: &mut f32, yaw: &mut f32, slip: &mut f32, dt: f32) {
        let held = controls.handbrake && *speed > 40.0;
        let (lock, swing) = if handling.slide > 0.0 {
            self.step(held, controls.steer, *speed, handling, dt)
        } else if held {
            (1.0, controls.steer)
        } else {
            (0.0, 0.0)
        };
        if (lock > 0.0 || swing != 0.0) && *speed > 40.0 {
            const HANDBRAKE_DECEL: f32 = 520.0;
            const HANDBRAKE_YAW_KICK: f32 = 1.45;
            const HANDBRAKE_MAX_SLIP: f32 = 0.34;
            *speed = (*speed - HANDBRAKE_DECEL * lock * dt).max(0.0);
            let mut speed_factor = ((*speed - 40.0) / 280.0).clamp(0.0, 1.0);
            if handling.slide > 0.0 {
                speed_factor *= ease_in_out(((*speed - SLIDE_SLOW) / SLIDE_SLOW_SPAN).clamp(0.0, 1.0));
            }
            let yaw_kick = swing * HANDBRAKE_YAW_KICK * handling.swing_share() * speed_factor;
            *yaw += yaw_kick * dt;
            let target_slip = -swing * HANDBRAKE_MAX_SLIP * speed_factor;
            *slip += (target_slip - *slip) * (8.0 * dt).clamp(0.0, 1.0);
        }
    }
}

/// How long the stick is held back at full throttle before a wheel lifts, and how far back that is.
const STUNT_HOLD: f32 = 0.3;
const STUNT_LEAN: f32 = 0.75;
/// [design] A pull back while steering is no wheelie: the bike leans less than this.
const STUNT_STEER_LEAN: f32 = 12.0_f32.to_radians();
/// [design] Above ~55 km/h the front comes up only on clear intent: the stick nearly all the way
/// back and kept there.
const STUNT_FAST_SPEED: f32 = 1100.0;
const STUNT_FAST_LEAN: f32 = 0.9;
const STUNT_FAST_HOLD: f32 = 0.7;
/// Past this the held wheelie comes up slower, around the balance point.
const WHEELIE_SLOW_ABOVE: f32 = 40.0_f32.to_radians();
/// With the stick part way back a wheelie drifts this fast away from the balance point, radians a second.
const WHEELIE_DRIFT: f32 = 0.2;
/// How quickly a lifted wheel takes up the rate the rider asks for.
const STUNT_RESPONSE: f32 = 10.0;
/// The most a stoppie lifts the rear with the stick at rest, and what full forward adds.
const STOPPIE_MOST: f32 = 45.0_f32.to_radians();
const STOPPIE_MOST_FORWARD: f32 = 20.0_f32.to_radians();
const STOPPIE_LONG_SPEED: f32 = 100.0;
/// Below this a stoppie comes down to an angle it falls back from, this far short of the balance
/// point, and it is there by the second speed: stopping throws nobody.
const STOPPIE_END_SPEED: [f32; 2] = [600.0, 200.0];
const STOPPIE_END_SHORT: f32 = 8.0_f32.to_radians();
/// How much of the brake slows the bike while it stands on the front wheel, so that it lasts.
const STOPPIE_BRAKE: f32 = 0.6;
/// The spin a plain ramp may hand the bike as it leaves the ground, radians a second.
const AIR_ENTRY_PITCH_RATE: f32 = 15.0_f32.to_radians();
/// How fast an untouched lean comes upright in the air.
const AIR_LEVEL_RATE: f32 = 2.0;

impl RideHandling {
    /// The script's numbers: angles in degrees.
    fn from_script(
        [accel, turn_g, turn_speed, fall, lift, air, land, slide, regrip, burn, lean, kick]: [f32; 12],
    ) -> Self {
        Self {
            accel,
            turn_g,
            turn_speed,
            fall: fall.to_radians(),
            lift: lift.to_radians(),
            air,
            land: land.to_radians(),
            slide,
            regrip,
            burn,
            lean: lean.to_radians(),
            kick,
        }
    }

    /// The most lean a turn may ask for, radians.
    fn lean_limit(self) -> f32 {
        if self.lean > 0.0 { self.lean.min(BANK_LIMIT_MOST) } else { BANK_LIMIT }
    }

    /// The handbrake's swing, as a share of the engine's own.
    fn swing_share(self) -> f32 {
        if self.kick > 0.0 { self.kick } else { 1.0 }
    }

    /// `rate` held to the turn the sideways g asked for allows at `v`.
    fn turn_rate(self, rate: f32, v: f32, gravity: f32) -> f32 {
        if self.turn_g <= 0.0 || v <= 0.0 {
            return rate;
        }
        let share = (v / self.turn_speed.max(1.0)).min(1.0);
        rate.min(self.turn_g * gravity * share / v)
    }

    /// The pitch rate a rider with the front wheel up is after: `back` is the stick pulled back,
    /// `lift` the angle off the road, `balance` where the bike balances.
    fn wheelie_rate(self, power: bool, back: f32, lift: f32, balance: f32) -> f32 {
        if !power {
            -1.6 * self.lift
        } else if back >= STUNT_LEAN {
            if lift < WHEELIE_SLOW_ABOVE { self.lift } else { 0.45 * self.lift }
        } else if back >= 0.2 {
            WHEELIE_DRIFT * ((lift - balance) / 30_f32.to_radians()).clamp(-1.0, 1.0)
        } else {
            -0.5 * self.lift
        }
    }
}
const BANK_SPEED: f32 = 150.0;

/// How fast the lean a steer asks for may move, radians a second (`accel`, a second squared). An `into` of 0 is no
/// limit at all, the stock ride; 0 for `up` or `flick` takes `into`, and 0 for `accel` is none.
#[derive(Clone, Copy, Debug, Default)]
struct LeanLimits {
    into: f32,
    up: f32,
    flick: f32,
    accel: f32,
}

/// The lean on its way to what the steer asks, and the angle the spring was left at behind it.
#[derive(Clone, Copy)]
struct Eased {
    lean: f32,
    rate: f32,
    left: f32,
}

#[derive(Default)]
struct Bank {
    /// The lean the steering asks for, which the bike itself only comes to after.
    aim: f32,
    angle: f32,
    velocity: f32,
    limits: LeanLimits,
    handling: RideHandling,
    eased: Option<Eased>,
}

impl Bank {
    #[cfg(test)]
    fn steer(&mut self, direct: f32, v: f32, gravity: f32, dt: f32) -> f32 {
        self.steer_with_limit(direct, v, gravity, BANK_LIMIT, dt, dt)
    }

    fn steer_with_limit(
        &mut self,
        direct: f32,
        v: f32,
        gravity: f32,
        limit: f32,
        dt: f32,
        clock: f32,
    ) -> f32 {
        let blend = ((v - REVERSE_SPEED) / (BANK_SPEED - REVERSE_SPEED)).clamp(0.0, 1.0);
        let blend = blend * blend * (3.0 - 2.0 * blend);
        let g = gravity.max(1.0);
        // r = v / direct, retaining the sign of the turn.
        let target = (v * direct / g).atan().clamp(-limit, limit) * blend;
        if target != 0.0 {
            static ON: std::sync::Once = std::sync::Once::new();
            ON.call_once(|| info!("mod ride: lean dynamics on"));
        }
        self.aim = target;
        let target = self.ease(target, clock);
        let w = 4.75 / BANK_TIME;
        let decay = (-w * dt).exp();
        let error = self.angle - target;
        let change = (self.velocity + w * error) * dt;
        let prev_angle = self.angle;
        self.angle = target + (error + change) * decay;
        self.velocity = (self.velocity - w * change) * decay;
        if prev_angle.abs() <= limit && self.angle.abs() > limit {
            self.angle = self.angle.clamp(-limit, limit);
            self.velocity = 0.0;
        }
        if let Some(eased) = &mut self.eased {
            eased.left = self.angle;
        }
        direct + blend * (g * self.angle.tan() / v.max(1.0) - direct)
    }

    /// Brings the bike upright, for a burnout on the spot.
    fn stand_up(&mut self, dt: f32) {
        self.aim = 0.0;
        self.velocity = 0.0;
        self.angle *= (-10.0 * dt).exp();
    }

    /// `target` held to the lean limits, `dt` being real seconds. Starts again from the lean as it is whenever
    /// anything but the spring has moved it (the air, a landing, a crash).
    fn ease(&mut self, target: f32, dt: f32) -> f32 {
        let l = self.limits;
        if l.into <= 0.0 {
            self.eased = None;
            return target;
        }
        let (mut lean, mut rate) = match self.eased {
            Some(e) if e.left == self.angle => (e.lean, e.rate),
            _ => (self.angle, 0.0),
        };
        if dt > 0.0 {
            let or_into = |v: f32| if v > 0.0 { v } else { l.into };
            let most = if target * lean < 0.0 && target.abs() > 1_f32.to_radians() {
                or_into(l.flick)
            } else if target.abs() < lean.abs() - 0.5_f32.to_radians() {
                or_into(l.up)
            } else {
                l.into
            };
            let accel = if l.accel > 0.0 { l.accel } else { 1.0e6 };
            let error = target - lean;
            // No faster than it can still stop from, and no further than the target this step.
            let want = most.min((2.0 * accel * error.abs()).sqrt()).min(error.abs() / dt) * error.signum();
            rate += (want - rate).clamp(-accel * dt, accel * dt);
            lean += rate * dt;
        }
        self.eased = Some(Eased { lean, rate, left: self.angle });
        lean
    }

    fn integrate_scaled(
        &mut self,
        gravity: f32,
        pos: &mut Vec3,
        yaw: &mut f32,
        speed: &mut f32,
        RideStep { controls, reversing, up, top, accel_mult, feel, dt }: RideStep,
    ) {
        let dt = dt.clamp(0.0, MAX_DT);
        let walking =
            *speed <= 0.0 && (controls.gas > 0.0 || (controls.brake > 0.0 && reversing));
        let own = self.handling.accel;
        *speed = if own > 0.0 && controls.gas > 0.0 && controls.brake <= 0.0 && *speed >= 0.0 {
            let v = (*speed).min(top);
            let drive = controls.gas.min(1.0) * ACCEL * own * accel_mult.max(0.1);
            (v + drive * (1.0 - (v / top).powi(6)) * dt).clamp(0.0, top)
        } else {
            next_speed_scaled(*speed, controls.gas, controls.brake, reversing, top, accel_mult, dt)
        };
        let rate = if walking || *speed < 0.0 {
            TURN_CREEP
        } else {
            self.handling.turn_rate(turn_rate(*speed, top), *speed, gravity)
        };
        let steer_input = if up {
            controls.steer * WHEELIE_STEER_SCALE
        } else {
            controls.steer
        };
        let lean_limit = if up { WHEELIE_LEAN_LIMIT } else { self.handling.lean_limit() };
        let direct = steer_input * rate * feel.steering;
        *yaw += self.steer_with_limit(direct, *speed, gravity, lean_limit, dt * feel.lean_response, dt) * dt;
        let (s, c) = yaw.sin_cos();
        *pos += Vec3::new(c, s, 0.0) * (*speed * dt);
    }
}

/// The per-tick inputs for one step of the bike's speed, turn and lean integration.
#[derive(Clone, Copy)]
struct RideStep {
    feel: RideFeel,
    /// Rider input for this tick.
    controls: RideControls,
    /// Whether the bike is in reverse.
    reversing: bool,
    /// Whether the front wheel is up (a wheelie).
    up: bool,
    /// Top speed in game units a second.
    top: f32,
    /// Engine upgrade multiplier on acceleration (1.0 for stock).
    accel_mult: f32,
    /// Time step in seconds.
    dt: f32,
}

#[cfg(test)]
impl RideStep {
    /// A stock-engine step (no acceleration scaling).
    fn new(controls: RideControls, reversing: bool, up: bool, top: f32, dt: f32) -> Self {
        Self { controls, reversing, up, top, accel_mult: 1.0, feel: default(), dt }
    }
}

// [design] Bar lock and return speed are independent of chassis yaw.
const MAX_STEER_ANGLE: f32 = 25.0_f32.to_radians();

// [design] Reduce lock smoothly as the chassis takes over.
const FAST_LOCK: f32 = 4_f32.to_radians();
const BAR_SPEED: f32 = 300.0;
const BAR_EASE: f32 = 16.0;

fn steer_angle(angle: f32, input: f32, speed: f32, dt: f32) -> f32 {
    let step = 6.0 * dt;
    let lock = MAX_STEER_ANGLE + (FAST_LOCK - MAX_STEER_ANGLE) * (speed.abs() / BAR_SPEED).min(1.0);
    angle + (input.clamp(-1.0, 1.0) * lock - angle).clamp(-step, step)
}

/// The drawn bars follow [`steer_angle`] softly, so they do not snap to the lock: critically
/// damped, a full turn takes about 0.3 s. Handling keeps the quicker angle.
fn ease_bars(shown: &mut f32, rate: &mut f32, target: f32, dt: f32) {
    let decay = (-BAR_EASE * dt).exp();
    let error = *shown - target;
    let change = (*rate + BAR_EASE * error) * dt;
    *rate = (*rate - BAR_EASE * change) * decay;
    *shown = (target + (error + change) * decay).clamp(-MAX_STEER_ANGLE, MAX_STEER_ANGLE);
}

const MAX_GRADE_ANGLE: f32 = 50_f32.to_radians();
// [design] One tyre radius inside each end.
const AXLE_OFFSET: f32 = HALF[0] - 23.2;
// [design] Step allowance uphill and maximum drop per fixed tick.
const STEP_HEIGHT: f32 = 25.0;
/// The clearance while the bike is in the air or has just come down: an edge of the ground under
/// its level box is no wall then, and a wall still stands well above this.
const LANDING_CLEARANCE: f32 = 50.0;
// [design] 256 synthetic IDs after Phase 3B sculpt colliders, below lambdas.
// Phase 2D uses 6000..7000 and its trunks use 7000..8000.
const RIDE_IDS: std::ops::Range<u32> = 0xFE7F_F000..0xFE7F_F100;
const HALF: [f32; 3] = [80.5, 28.0, 38.5]; // [design] 2.3 x 0.8 x 1.1 m
/// Chassis half extents along the right, forward and up axes of the rendered ride frame.
pub const RIDE_HALF_EXTENTS: Vec3 = Vec3::new(HALF[1], HALF[0], HALF[2]);
// [design] Compound boxes in bike-local game units (+X forward, +Y left, +Z up; 70 u/m)
// matching the motorcycle body (lower frame/wheels, tank/fairing, handlebars) while
// staying within HALF.
const CHASSIS_BOXES: [([f32; 3], [f32; 3]); 3] = [
    ([0.0, 0.0, 23.1], [77.0, 10.5, 23.1]),
    ([31.5, 0.0, 51.8], [28.0, 11.2, 14.0]),
    ([33.25, 0.0, 70.7], [8.75, 28.0, 6.3]),
];

/// A bike slower than this, game units/s, stands: its driver steps off.
const LEAVE_SPEED: f32 = 8.0;
/// [design] Behind somebody the bike is not the player's to stop. They step off up to a walking
/// pace, game units/s, the host as any other player.
const STEP_OFF_SPEED: f32 = 175.0;

/// Feet on a bike, from its middle: forward and sideways reach, least and greatest height.
const UNDERFOOT: [f32; 4] = [90.0, 32.0, 15.0, 110.0];

// A rider marker opts a mesh into riding. Respect a manual TMR off even on respawn.
fn register_parked(
    mut ride: ResMut<RideToggle>,
    added: Query<Entity, Added<RideMesh>>,
    bikes: Bikes,
) {
    for root in &added {
        if !ride.explicitly_disabled {
            ride.enabled = true;
        }
        // Console mount can run before the first physics tick.
        if ride.mounted.as_ref().is_some_and(|m| m.root == root) || ride.downed.contains_key(&root)
        {
            continue;
        }
        let Ok((_, mesh, tf, _)) = bikes.roots.get(root) else {
            continue;
        };
        let pitch = (tf.rotation * Vec3::X).y.clamp(-1.0, 1.0).asin();
        ride.parked.insert(
            root,
            Suspension {
                wheelbase_m: bikes.wheelbase_m(root, mesh, tf),
                pitch,
                grade: pitch,
                ..default()
            },
        );
    }
    ride.parked.retain(|root, _| bikes.roots.contains(*root));
    ride.remote_bikes.retain(|root, _| bikes.roots.contains(*root));
    ride.lying.retain(|root, _| bikes.roots.contains(*root));
}

fn step_parked(
    time: Res<Time<Fixed>>,
    mut ride: ResMut<RideToggle>,
    mut roots: Query<(&mut Transform, &Visibility, &RideMesh, Option<&RemoteHandling>)>,
    phys: Option<ResMut<PhysState>>,
    (vehicles, custom, script): (DriveVehicles, Option<Res<crate::vehicle_custom::VehicleCustomState>>, Option<Res<ScriptState>>),
    mut bars: Query<&mut Transform, Without<RideMesh>>,
    (mut commands, mut hits, mut feedback): (Commands, Option<ResMut<crate::vehicle_hits::VehicleHitQueue>>, Option<ResMut<crate::combat::HitFeedback>>),
) {
    // This system only runs while rides are enabled. A new reservation cannot
    // inherit a blow from a previous rider, even on the same mesh.
    let mut blows = feedback.as_deref_mut()
        .map(|f| std::mem::take(&mut f.remote_bike_knocks)).unwrap_or_default();
    let Some(mut phys) = phys else { return };
    let DriveVehicles { handle_tokens, assets, bridge: vehicles } = vehicles;
    phys.bike_anchors.clear();
    let cars = vehicles.as_deref().map(|b| b.vehicles_snapshot()).unwrap_or_default();
    let mut folded: Vec<(Entity, Vec3, f32, Vec3)> = Vec::new();
    // Parked bikes the ground no longer holds up: (root, pos, yaw, tip side).
    let mut fallen: Vec<(Entity, Vec3, f32, f32)> = Vec::new();
    // Bikes that threw the player this game moves them for.
    let mut thrown: Vec<(ThrownGuest, DownedBike)> = Vec::new();
    let base_top = ride.speed_limit.unwrap_or(DEFAULT_TOP_SPEED);
    let RideToggle {
        parked, remote_bikes, pillion, chassis, local_pillion, stand_up_elsewhere, lean_limits, handling, wobble_limits, landing_fall, ..
    } = &mut *ride;
    for (&root, suspension) in parked.iter_mut() {
        // Another game moves these, or has them lie there: standing them on their stand here
        // would turn them away from the host's pose until it is drawn again.
        if (*local_pillion == Some(root) && !remote_bikes.contains_key(&root))
            || stand_up_elsewhere.contains(&root)
        {
            continue;
        }
        let Ok((mut tf, vis, mesh, profile)) = roots.get_mut(root) else {
            continue;
        };
        if *vis == Visibility::Hidden || vehicles.as_deref().is_some_and(|b| b.bike_crossing(root)) {
            continue;
        }
        let parked_yaw = || {
            let forward = tf.rotation * Vec3::X;
            (-forward.z).atan2(forward.x)
        };
        let pos = Vec3::from_array(space::to_game(tf.translation));
        let bike = chassis.get(&root).copied();
        if let Some(r) = remote_bikes.get_mut(&root) {
            phys.bike_anchors.push(pos.to_array());
            // The guest starts loading only after the host has landed. Do not
            // coast away, burn fuel or age into the safety brake under black.
            if r.gate_wait.is_some() {
                continue;
            }
            let yaw = *r.yaw.get_or_insert_with(parked_yaw);
            let dt = time.delta_secs().min(MAX_DT);
            r.age += dt;
            let limit = vehicles.as_deref().and_then(|b| {
                ride_power_key(root, b, &handle_tokens, &assets).map(|key| b.ride_power(&key))
            }).unwrap_or(1.0);
            let limits = ride_limits(root, vehicles.as_deref(), &handle_tokens);
            let record = handle_tokens.get(root).ok().and_then(|t| custom.as_deref()?.get_by_token(t.0));
            let (stage, armor) = record.map_or((0, 0), |v| (v.engine_stage, v.armor_tier));
            let (top, accel_mult) = crate::vehicle_custom::apply_bike_upgrades(base_top, 1.0, stage, armor);
            suspension.feel = vehicles.as_deref()
                .and_then(|b| b.ride_feel(handle_tokens.get(root).ok()?.0))
                .unwrap_or_default();
            let handling = r.mode.resolve(*handling, profile, suspension, dt);
            suspension.handling = handling;
            let rising = r.stand.as_ref().is_some_and(Settle::lying);
            let held = rising || r.age > 0.4;
            let mut c = if held { RideControls::HELD } else {
                RideControls { weight_shift: r.weight, ..r.controls.limited(r.speed, limit) }
            };
            let (reversing, clutch_pop) = r.assist.step(r.speed, c, dt);
            let stop = c.handbrake;
            let before = r.speed;
            let flying = suspension.airborne();
            let burning = r.burnout.held(handling.burn, &mut c, r.speed, !flying);
            let half = suspension.half_wheelbase_u();
            let (mut to, mut heading) = (pos, yaw);
            if flying {
                let way = *r.flight_yaw.get_or_insert(yaw);
                to += Vec3::new(way.cos(), way.sin(), 0.0) * r.speed * dt;
                r.bank.velocity = 0.0;
                r.slide = default();
            } else if burning {
                r.bank.stand_up(dt);
                r.slide = default();
                r.slip = 0.0;
                r.burnout.step(handling.burn, c.steer, (&mut to, &mut heading, &mut r.speed), half, dt);
            } else {
                let mut controls = c;
                if stop {
                    controls.gas = 0.0;
                }
                if held {
                    // A lost driver must brake to rest, including from reverse.
                    controls = controls.to_a_stop(r.speed);
                    r.slide = default();
                }
                r.bank.limits = *lean_limits;
                r.bank.handling = handling;
                r.bank.integrate_scaled(
                    phys.world.params.gravity, &mut to, &mut heading, &mut r.speed,
                    RideStep {
                        // As this player's own bike, or a friend's stoppie would be shorter.
                        controls: RideControls { brake: controls.brake * suspension.brake_share(), ..controls },
                        reversing,
                        up: suspension.is_up(),
                        top,
                        accel_mult,
                        feel: suspension.feel,
                        dt,
                    },
                );
                r.slide.apply(controls, handling, &mut r.speed, &mut heading, &mut r.slip, dt);
            }
            let turn = if dt > 0.0 { (heading - yaw) / dt } else { 0.0 };
            r.steering = steer_angle(r.steering, c.steer, r.speed, dt);
            r.skid = [
                wheel_slip(r.speed, wheel_lateral(r.speed, r.slip, turn, half, r.steering), false),
                if burning { 1.0 } else { wheel_slip(r.speed, wheel_lateral(r.speed, r.slip, turn, -half, 0.0), stop) },
            ];
            ease_bars(&mut r.bar_angle, &mut r.bar_rate, r.steering, dt);
            if r.bars.is_none() {
                if let Some((node, rest)) = mesh.steer.and_then(|node| Some((node, *bars.get(node).ok()?))) {
                    r.bars = Some((node, rest.rotation));
                    commands.entity(node).try_insert_if_new((
                        BikePart("bike_steer"),
                        DrawnSteps { prev: rest, cur: rest, shown: rest },
                    ));
                }
            }
            for (wheel, (node, name)) in r.wheels.iter_mut()
                .zip([(mesh.wheel_f, "bike_wheel_f"), (mesh.wheel_r, "bike_wheel_r")])
            {
                if wheel.is_none() {
                    *wheel = node.and_then(|node| Some((node, *bars.get(node).ok()?)));
                    if let Some((node, rest)) = *wheel {
                        commands.entity(node).try_insert_if_new((
                            BikePart(name),
                            DrawnSteps { prev: rest, cur: rest, shown: rest },
                        ));
                    }
                }
            }
            let went = r.speed;
            let incoming = bike_horizontal_velocity(yaw, r.slip, went, r.flight_yaw) + Vec3::Z * suspension.vz;
            let clearance = if flying { LANDING_CLEARANCE } else { STEP_HEIGHT };
            let sweep = constrain_with_pillion(&mut phys, (pos, yaw), &mut to, &mut heading,
                &mut r.speed, ([bike, pillion.get(&root).copied()], r.actor, clearance, suspension.grade), &mut r.slip);
            if !flying && matches!(sweep, Sweep::Clear(_)) {
                r.slip *= (-4.0 * dt).exp();
            }
            let struck = match &sweep {
                Sweep::Hit(_, normal, hit) | Sweep::Loose(_, normal, _, hit)
                    if limits.is_none() || hit.throws() =>
                {
                    let mass = if let Sweep::Loose(_, _, mass, _) = sweep { Some(mass) } else { None };
                    (*normal, went.abs(), mass)
                }
                _ => (0.0, went.abs(), None),
            };
            let (road, normal, _) = probe_axles_with_normal(&mut phys, to, heading,
                suspension.pitch, half, bike, 4096.0);
            let steering = r.bars;
            let mut draw_bars = |angle| {
                if let Some((node, rest)) = steering {
                    if let Ok(mut bar) = bars.get_mut(node) {
                        bar.rotation = rest * Quat::from_rotation_y(angle);
                    }
                }
            };
            r.waiting_for_road = road == [None; 2];
            if r.waiting_for_road {
                // The bike waits here for collision. Leave no kick to resume on the next road.
                r.wobble = default();
                if r.last_rotation == Some(tf.rotation) {
                    tf.rotation = bike_rotation(yaw, suspension.pitch, r.lean);
                    r.last_rotation = Some(tf.rotation);
                }
                draw_bars(r.bar_angle);
                r.speed = 0.0;
                r.wheel_speed = [0.0; 2];
                continue;
            }
            let foot = if comes_to_rest(r.speed, before) && !flying && !suspension.is_up() {
                foot_ground(&mut phys, to, None, Quat::from_rotation_z(heading) * Vec3::Y, bike)
            } else {
                None
            };
            if went.abs() >= crate::vehicle_hits::MIN_IMPACT_SPEED_MPS * UNITS_PER_M {
                if let Some(q) = hits.as_deref_mut() {
                    let offset = Vec3::Z * HALF[2];
                    let rear = pillion.get(&root).copied();
                    for hit in phys.world.sweep_actors_box(
                        (pos + offset).to_array(), (to + offset).to_array(),
                        [heading.cos(), heading.sin()], HALF, Some(r.actor),
                    ) {
                        if Some(hit.actor_id) == rear { continue; }
                        q.pending.push(crate::vehicle_hits::PendingVehicleHit {
                            source: crate::vehicle_hits::VehicleHitSource::RemoteBike(root, r.generation),
                            vehicle_label: "motorcycle".to_owned(),
                            vehicle_mass_kg: crate::vehicle_hits::BIKE_MASS_KG,
                            vehicle_vel_mps: (incoming / UNITS_PER_M).to_array(),
                            actor_id: hit.actor_id,
                            attacker: Some(FormId(r.actor)),
                            point: hit.point,
                            normal: hit.normal,
                        });
                    }
                }
            }
            r.finish_lean(foot, dt);
            let fell = (-suspension.vz).max(0.0);
            let rose = suspension.vz;
            let flown = (suspension.pitch, suspension.pitch_rate, suspension.pitch_mode);
            let outcome = suspension.step_with_pitch(
                &mut to.z,
                road,
                PitchInput {
                    // A burnout lifts neither wheel.
                    gas: if burning || stop { 0.0 } else { c.gas },
                    brake: if burning { 0.0 } else { c.brake },
                    weight_shift: if burning { 0.0 } else { c.weight_shift },
                    speed: before,
                    top_speed: top,
                    clutch_pop,
                    lean: if rising { 0.0 } else { r.lean },
                    flying,
                },
                phys.world.params.gravity,
                dt,
            );
            let landed = (flying && !suspension.airborne() && !rising).then(|| {
                // Judged on the attitude it flew in with, as the own bike is.
                (suspension.pitch, suspension.pitch_rate, suspension.pitch_mode) = flown;
                (evaluate_air_landing(heading, suspension.pitch, r.lean, r.flight_yaw, went, normal), fell)
            });
            if *local_pillion == Some(root) && (flying || landed.is_some()) {
                *landing_fall = landed.as_ref().map_or(0.0, |(_, fall)| *fall);
            }
            if let Some((landing, fall)) = &landed {
                info!("mod ride: another player's bike landed pitch_err={:.1} lean_err={:.1} fall_speed={fall:.0}",
                    landing.pitch_err.to_degrees(), landing.lean_err.to_degrees());
            }
            let step = GuestStep { outcome, landed, struck, speed: Vec2::new(went, rose).length() };
            let shaking = r.wobble.bars() != 0.0 || r.wobble.lean() != 0.0;
            let blow = blows.remove(&(r.actor, r.generation)).and_then(|list| {
                // DOWN and LYING can reach the host between the hit and this step.
                // Skip only the superseded blast, before either seat is thrown.
                list.into_iter().find(|k| {
                    if k.kind == KnockKind::Explosion && script.as_deref()
                        .and_then(|s| s.rt.as_ref()).is_some_and(|rt| {
                            let driver = FormId(r.actor);
                            rt.game.is_dead(driver) || rt.game.knockout(driver).is_some()
                        })
                    {
                        return false;
                    }
                    limits.map_or_else(|| k.knocks_off(), |t| k.passes_limits(t))
                })
            });
            let crash = blow.map(|k| (CrashKind::Knock(k), step.speed))
                .or_else(|| guest_crash(suspension, r.lean, limits, &step)).filter(|_| !rising).or_else(|| {
                if rising {
                    return None;
                }
                sweep.wobble(&mut r.wobble, struck.0, *wobble_limits, heading, dt);
                let input = if r.age > 0.4 { RideControls::HELD } else { r.controls };
                r.wobble.step(input.steer, input.gas, r.speed, suspension.airborne(), dt).then(|| {
                    info!("mod ride: another player's bike crashed by its wobble");
                    (CrashKind::Impact, went.abs().max(CRASH_IMPACT_SPEED))
                })
            });
            if let Some((kind, lost)) = crash {
                // Once settled, the next rider can read this node as the rest turn.
                draw_bars(if shaking { 0.0 } else { r.bar_angle });
                r.lean += r.wobble.lean();
                let forward = Quat::from_rotation_z(heading) * Vec3::X;
                let velocity = bike_horizontal_velocity(heading, r.slip, went, r.flight_yaw) + Vec3::Z * rose;
                let spin = bike_angular_velocity(heading, turn, r.bank.velocity, suspension.pitch_rate);
                tf.translation = space::to_bevy(to.to_array());
                tf.rotation = bike_rotation(heading, suspension.pitch, r.lean);
                let seat = to + bike_frame_from_rotation(tf.rotation) * Vec3::Z * SEAT_OVER_ROOT;
                let throw = match kind {
                    CrashKind::Flip(flip) => flip_crash_throw(to, seat, velocity, spin, forward, flip),
                    CrashKind::Knock(k) => knock_throw(to, seat, velocity, spin, forward, &k),
                    CrashKind::Impact => crash_throw(to, seat, velocity, spin, forward, lost),
                };
                info!("mod ride: another player's bike crashed: {kind:?} lost={lost:.0} speed={went:.0} pitch={:.1} lean={:.1}",
                    suspension.pitch.to_degrees(), r.lean.to_degrees());
                let out = crash_push_dir(throw.throw_vel, forward);
                let mut lies = std::mem::take(suspension);
                lies.pitch = lies.grade + wrap_angle(lies.pitch - lies.grade);
                lies.pitch_mode = PitchMode::Grounded;
                (lies.pitch_rate, lies.peak_rel_pitch, lies.nod) = (0.0, 0.0, None);
                let start_lean = wrap_angle(r.lean);
                let (coast, slip, side) = match kind {
                    CrashKind::Knock(k) => knock_bike_shove(heading, velocity, &k),
                    _ => (r.speed, r.slip, tip_side(start_lean)),
                };
                thrown.push((
                    ThrownGuest { root, actor: r.actor, velocity: throw.throw_vel.to_array(), spin: throw.angvel.to_array(), out: [out.x, out.y] },
                    DownedBike {
                        pos: to,
                        yaw: heading,
                        speed: coast,
                        slip,
                        start_lean,
                        target_lean: side * TIP_ANGLE,
                        tip_elapsed: 0.0,
                        suspension: lies,
                        spin: r.spin[1],
                        wheel_speed: went,
                        wheels: r.wheels,
                        steering: r.bars,
                    },
                ));
                continue;
            }
            draw_bars(bars_with_wobble(r.bar_angle, r.wobble));
            if landed.is_some() {
                suspension.touch_down(&mut to.z, road, (r.lean, fell, went));
            }
            if !suspension.airborne() {
                r.flight_yaw = None;
            }
            tf.translation = space::to_bevy(to.to_array());
            tf.rotation = bike_rotation(heading, suspension.pitch, r.lean + r.wobble.lean());
            r.yaw = Some(heading);
            r.last_rotation = Some(tf.rotation);
            r.roll(suspension.comp, c.handbrake, dt);
            if burning {
                r.wheel_speed = [0.0, BURN_SPIN];
                r.spin[1] = wheel_angle(r.spin[1], BURN_SPIN * dt);
            }
            for (i, (node, rest)) in r.wheels.iter().enumerate().filter_map(|(i, w)| Some((i, (*w)?))) {
                if let Ok(mut wheel) = bars.get_mut(node) {
                    *wheel = wheel_pose(rest, r.spin[i], suspension.comp[i] - suspension.sag(i), tf.scale.y);
                }
            }
            continue;
        }
        let yaw = parked_yaw();
        let (road, normal, _) = probe_axles_with_normal(
            &mut phys,
            pos,
            yaw,
            suspension.pitch,
            suspension.half_wheelbase_u(),
            bike,
            4096.0,
        );
        // The mesh can arrive before collision streams in. Don't fall through an unloaded cell.
        if road == [None; 2] {
            suspension.vz = 0.0;
            continue;
        }
        suspension.step(
            &mut tf.translation.y,
            road,
            0.0,
            phys.world.params.gravity,
            time.delta_secs(),
        );
        if let Some(mut settle) = suspension.settle {
            let k = settle.step(time.delta_secs());
            suspension.stand_lean = settle.from + (STAND_LEAN - settle.from) * k;
            if let Some((node, left, rest)) = suspension.bars {
                if let Ok(mut bar) = bars.get_mut(node) {
                    bar.rotation = left.slerp(rest, k);
                }
            }
            for (node, rest) in suspension.wheels.into_iter().flatten() {
                if let Ok(mut wheel) = bars.get_mut(node) {
                    wheel.translation = wheel.translation.lerp(rest.translation, k);
                }
            }
            suspension.settle = (k < 1.0).then_some(settle);
            if suspension.settle.is_none() {
                suspension.bars = None;
                suspension.wheels = [None; 2];
            }
        } else {
            let step = STAND_LEAN_RATE * time.delta_secs();
            suspension.stand_lean += (STAND_LEAN - suspension.stand_lean).clamp(-step, step);
        }
        tf.rotation = bike_rotation(yaw, suspension.pitch, suspension.stand_lean);
        // Standing on the ground: over an edge, or on a slope too steep for the stand, the
        // bike falls over instead of hanging there.
        if !suspension.airborne() {
            let at = pos.with_z(tf.translation.y);
            let half_wb_u = suspension.half_wheelbase_u();
            let ground = probe_ground(&mut phys, at, bike, 4096.0);
            let overhang = overhang_side(road, ground, at.z, suspension.pitch, half_wb_u);
            if overhang != 0.0 {
                fallen.push((root, at, yaw, tip_side(suspension.stand_lean)));
                continue;
            }
            if !stand_holds(normal) {
                let side = fall_side(yaw, normal, tip_side(suspension.stand_lean));
                fallen.push((root, at, yaw, side));
                continue;
            }
        }
        let middle = pos + Vec3::Z * 30.0;
        if let Some(car) = cars.iter().find(|c| {
            let vel = Vec3::from_array(c.linear_vel);
            stand_folds(vel)
                && crate::vehicle_prompt::distance_to(c, middle)
                    < STAND_HIT_REACH + vel.length() * STAND_HIT_LOOKAHEAD_S
        }) {
            folded.push((root, pos, yaw, Vec3::from_array(car.linear_vel)));
        }
    }
    // Parked roots come from a HashMap. Cell requests determine Rapier
    // insertion order, so give equal sets of remote bikes a stable order.
    phys.bike_anchors.sort_unstable_by_key(|p| fnv_world::cell_of(p[0], p[1]));
    for (guest, bike) in thrown {
        ride.parked.remove(&guest.root);
        ride.remote_bikes.remove(&guest.root);
        ride.downed.insert(guest.root, bike);
        ride.thrown_guests.push(guest);
        // Whoever sits behind comes off with them, as fast.
        if let Some(actor) = ride.pillion(guest.root) {
            if let Some(rear) = ride.host_pillion.as_mut().filter(|r| r.root == guest.root && actor == FormId::PLAYER_REF.0) {
                rear.thrown = true;
            }
            ride.thrown_guests.push(ThrownGuest { actor, ..guest });
        }
    }
    if let Some(mut f) = feedback.filter(|f| !ride.remote_bikes.is_empty() || !f.remote_bike_drivers.is_empty()) {
        f.remote_bike_drivers.clear();
        f.remote_bike_drivers.extend(ride.remote_bikes.values().map(|r| (r.actor, r.generation)));
    }
    for (root, pos, yaw, vel) in folded {
        let Some(suspension) = ride.parked.remove(&root) else { continue };
        let steering = suspension.bars.map(|(node, _, rest)| (node, rest));
        let wheels = suspension.wheels;
        let (speed, slip, side) = stand_fold_shove(yaw, vel);
        info!("mod ride: parked bike knocked over by a vehicle at {:.0} u/s", vel.length());
        ride.downed.insert(
            root,
            DownedBike {
                pos,
                yaw,
                speed,
                slip,
                start_lean: suspension.stand_lean,
                target_lean: side * TIP_ANGLE,
                tip_elapsed: 0.0,
                suspension,
                spin: 0.0,
                wheel_speed: 0.0,
                wheels,
                steering,
            },
        );
    }
    for (root, pos, yaw, side) in fallen {
        let Some(suspension) = ride.parked.remove(&root) else { continue };
        let steering = suspension.bars.map(|(node, _, rest)| (node, rest));
        let wheels = suspension.wheels;
        info!("mod ride: parked bike fell over (edge or steep ground)");
        ride.downed.insert(
            root,
            DownedBike {
                pos,
                yaw,
                speed: 0.0,
                slip: 0.0,
                start_lean: suspension.stand_lean,
                target_lean: side * TIP_ANGLE,
                tip_elapsed: 0.0,
                suspension,
                spin: 0.0,
                wheel_speed: 0.0,
                wheels,
                steering,
            },
        );
    }
}

fn sync_chassis(
    mut ride: ResMut<RideToggle>,
    phys: Option<ResMut<PhysState>>,
    roots: Query<(Entity, &Transform, &Visibility), With<RideMesh>>,
) {
    let Some(mut phys) = phys else {
        ride.chassis.clear();
        return;
    };
    let world = &mut phys.world;
    ride.chassis.retain(|root, id| {
        if !world.ref_object_keyframed(*id, 0) {
            return false;
        }
        if roots
            .get(*root)
            .is_ok_and(|(_, _, v)| *v != Visibility::Hidden)
        {
            return true;
        }
        world.remove_ref(*id);
        false
    });
    for (root, tf, vis) in &roots {
        if *vis == Visibility::Hidden {
            continue;
        }
        let position = space::to_game(tf.translation);
        let id = if let Some(&id) = ride.chassis.get(&root) {
            id
        } else {
            let Some(id) = RIDE_IDS.into_iter().find(|&id| {
                !ride.chassis.values().any(|v| *v == id)
                    && world.add_kinematic_boxes(id, position, &CHASSIS_BOXES)
            }) else {
                continue;
            };
            world.track_npc_obstacle_ref(id);
            ride.chassis.insert(root, id);
            static ON: std::sync::Once = std::sync::Once::new();
            ON.call_once(|| info!("mod ride: collision on"));
            id
        };
        let basis = |axis| Vec3::from_array(space::to_game(tf.rotation * axis));
        let pose = fnv_phys::RefPose {
            form_id: id,
            position,
            rotation: Mat3::from_cols(basis(Vec3::X), basis(Vec3::NEG_Z), basis(Vec3::Y))
                .transpose()
                .to_cols_array(),
            scale: 1.0,
        };
        world.pose_ref_object(
            &pose,
            0,
            &fnv_collide::Iso::IDENTITY,
            &fnv_collide::Iso::IDENTITY,
        );
        // Nobody walks up a standing bike's wheel; one that lies down is stepped over.
        world.set_ref_no_step(id, (tf.rotation * Vec3::Y).y > 0.7);
    }
    world.refresh_npc_obstacles();
    if let Some(m) = ride.mounted.as_ref() {
        if let Some(c) = phys.player.as_mut() {
            c.carrier = ride.chassis.get(&m.root).copied().map(fnv_phys::Key::Ref);
        }
    }
}

// Authored wheel centres are at loaded ride height, in game units (70/m).
const TRAVEL: [f32; 2] = [8.4, 7.0];
const SAG: [f32; 2] = [0.3 * TRAVEL[0], 0.3 * TRAVEL[1]];
// [owner-feel] Damper gain c/sqrt(k): ~1.1 critical on two wheels, ~0.78 on one wheel.
const SUSPENSION_DAMPING: f32 = 2.2;
// [owner-feel] Smooth road grade while one wheel is airborne to damp terrain jitter.
const GRADE_SMOOTH_TAU: f32 = 0.10;
type Road = [Option<f32>; 2];
// [design] A nose (or tail) still up after a landing falls this fast, radians a second squared.
const NOSE_FALL_ACCEL: f32 = 25.0;
// [design] One further off level than this after a landing falls; a level landing only dips.
const NOSE_FALL_FROM: f32 = 0.09;
// [design] Past level the forks give, quickly in and slowly out again: [frequency, damping ratio].
const NOSE_GIVE_IN: [f32; 2] = [45.0, 0.45];
const NOSE_GIVE_OUT: [f32; 2] = [14.0, 0.8];
// [design] The furthest past level, radians: about the fork's travel.
const NOSE_GIVE_MOST: f32 = 0.08;
// [design] How fast a level landing at full weight dips the nose, radians a second.
const NOSE_LANDING_KICK: f32 = 4.0;

/// The nose after a landing.
#[derive(Clone, Copy, Debug)]
struct Nod {
    /// Which end was up: 1 the nose, -1 the tail. The other is the pivot.
    side: f32,
    /// How fast that end rises from the road, radians a second.
    rate: f32,
    /// It has reached the road, and the forks have it.
    landed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PitchMode {
    #[default]
    Grounded,
    Wheelie,
    Stoppie,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlipKind {
    Wheelie,
    Stoppie,
}

#[derive(Clone, Copy, Debug, Default)]
struct PitchInput {
    gas: f32,
    brake: f32,
    weight_shift: f32,
    speed: f32,
    top_speed: f32,
    clutch_pop: bool,
    lean: f32,
    /// It came into this step in the air: a wheel that touches in it does not turn the bike yet, so
    /// that the touchdown is judged on the pitch it flew in with. Turned toward the ground first,
    /// the wheel can leave it again, and the bike flies on at a pitch it never had.
    flying: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PitchStepOutcome {
    flip: Option<FlipKind>,
    landing_crash: bool,
    landing_rate: f32,
    landing_signed_rate: f32,
    landing_kick: f32,
}

/// A lean going over to the one it is due: where it started and how long ago.
#[derive(Clone, Copy)]
struct Settle {
    from: f32,
    age: f32,
    /// Seconds the whole way takes.
    time: f32,
}

impl Settle {
    fn new(from: f32) -> Self {
        Self { from, age: 0.0, time: SETTLE_TIME }
    }

    /// Up off the ground from `from`, where it lies.
    fn rising(from: f32, rise: RideRise) -> Self {
        Self { from, age: -rise.wait, time: rise.time }
    }

    fn lying(&self) -> bool {
        self.from.abs() > LYING_LEAN
    }

    /// Takes `dt` seconds more and returns the share of the way gone, eased at both ends.
    fn step(&mut self, dt: f32) -> f32 {
        self.age += dt.max(0.0);
        self.share()
    }

    /// The share of the way gone.
    fn share(&self) -> f32 {
        let k = (self.age / self.time).clamp(0.0, 1.0);
        k * k * (3.0 - 2.0 * k)
    }
}

struct Suspension {
    feel: RideFeel,
    handling: RideHandling,
    /// Seconds the stick has been held back at full throttle.
    stunt_held: f32,
    /// Under a mod's air handling: the stick was already held on the ground, so it turns nothing in
    /// the air until it has been let go once.
    carried: bool,
    wheelbase_m: f32,
    vz: f32,
    pitch: f32,
    pitch_rate: f32,
    grade: f32,
    comp: [f32; 2],
    pitch_mode: PitchMode,
    peak_rel_pitch: f32,
    nod: Option<Nod>,
    /// Parked only: the lean the side stand has eased the bike to (radians).
    stand_lean: f32,
    /// Parked only: just got off, the bike still going over from the rider's lean to the stand's.
    settle: Option<Settle>,
    /// Parked only: bars still coming straight: the node, its turn when left, its turn at rest.
    bars: Option<(Entity, Quat, Quat)>,
    /// Parked only: wheels still coming back to where the model has them: the node and that place.
    wheels: [Option<(Entity, Transform)>; 2],
}

impl Default for Suspension {
    fn default() -> Self {
        Self {
            feel: default(),
            handling: default(),
            stunt_held: 0.0,
            carried: false,
            wheelbase_m: DEFAULT_WHEELBASE_M,
            vz: 0.0,
            pitch: 0.0,
            pitch_rate: 0.0,
            grade: 0.0,
            comp: [0.0; 2],
            pitch_mode: PitchMode::Grounded,
            peak_rel_pitch: 0.0,
            nod: None,
            stand_lean: 0.0,
            settle: None,
            bars: None,
            wheels: [None; 2],
        }
    }
}

impl Suspension {
    fn travel(&self, i: usize) -> f32 {
        TRAVEL[i] * self.feel.travel
    }

    // Keep the unloaded wheel offset and spring force consistent at ride height.
    fn sag(&self, i: usize) -> f32 {
        SAG[i] * self.feel.travel / self.feel.stiffness
    }

    fn half_wheelbase_u(&self) -> f32 {
        0.5 * self.wheelbase_m * UNITS_PER_M
    }

    fn d_rear(&self, weight_shift: f32) -> f32 {
        let shift = weight_shift.clamp(-1.0, 1.0) * RIDER_SHIFT_M;
        (0.5 * self.wheelbase_m - COM_BEHIND_MID + shift).max(0.05)
    }

    fn d_front(&self, weight_shift: f32) -> f32 {
        let shift = weight_shift.clamp(-1.0, 1.0) * RIDER_SHIFT_M;
        (0.5 * self.wheelbase_m + COM_BEHIND_MID - shift).max(0.05)
    }

    fn wheelie_balance(&self, weight_shift: f32) -> f32 {
        self.d_rear(weight_shift).atan2(COM_HEIGHT)
    }

    fn stoppie_balance(&self, weight_shift: f32) -> f32 {
        self.d_front(weight_shift).atan2(COM_HEIGHT)
    }

    fn rel_pitch(&self) -> f32 {
        self.pitch - self.grade
    }

    /// How far off the road a stunt bike's rear is held up at `speed`.
    fn stoppie_most(&self, weight_shift: f32, speed: f32) -> f32 {
        let shift = weight_shift.clamp(-1.0, 1.0);
        let most = STOPPIE_MOST + shift.max(0.0) * STOPPIE_MOST_FORWARD;
        // Gravity goes by the level, the held angle by the road.
        let end = (self.stoppie_balance(shift) - STOPPIE_END_SHORT + self.grade).clamp(0.0, most);
        let [from, to] = STOPPIE_END_SPEED;
        end + (most - end) * ((speed - to) / (from - to)).clamp(0.0, 1.0)
    }

    /// The share of the brake that slows the bike now.
    fn brake_share(&self) -> f32 {
        if self.handling.lift > 0.0 && self.is_stoppie() { STOPPIE_BRAKE } else { 1.0 }
    }

    fn is_wheelie(&self) -> bool {
        self.pitch_mode == PitchMode::Wheelie && self.rel_pitch() > PITCH_UP_THRESHOLD
    }

    fn is_stoppie(&self) -> bool {
        self.pitch_mode == PitchMode::Stoppie && -self.rel_pitch() > PITCH_UP_THRESHOLD
    }

    fn is_up(&self) -> bool {
        self.is_wheelie() || self.is_stoppie()
    }

    fn force_wheelie(&mut self, z: &mut f32, target_pitch: f32) {
        static ON: std::sync::Once = std::sync::Once::new();
        ON.call_once(|| info!("mod ride: wheelie dynamics on"));
        let old_pitch = self.pitch;
        self.pitch_mode = PitchMode::Wheelie;
        self.pitch = target_pitch;
        self.pitch_rate = 0.0;
        self.peak_rel_pitch = self.rel_pitch().abs();
        *z += self.half_wheelbase_u() * (target_pitch.sin() - old_pitch.sin());
        self.comp[0] = 0.0;
        self.comp[1] = (2.0 * self.sag(1)).min(self.travel(1));
    }

    fn airborne(&self) -> bool {
        self.comp == [0.0; 2]
    }

    /// Parked: how far the bars still are from straight, radians.
    fn bars_turn(&self) -> f32 {
        self.bars.map_or(0.0, |(_, left, rest)| {
            (rest.inverse() * left).to_scaled_axis().y * (1.0 - self.settle.map_or(1.0, |s| s.share()))
        })
    }

    fn compression(&self, road: Road, z: f32, up: f32) -> [f32; 2] {
        let rise = self.half_wheelbase_u() * self.pitch.sin();
        std::array::from_fn(|i| {
            let axle = z + if i == 0 { rise } else { -rise };
            road[i].map_or(0.0, |h| (self.sag(i) + (h - axle) / up).clamp(0.0, self.travel(i)))
        })
    }

    /// The wheels and springs as the bike now sits, for a pitch changed outside a step: else one
    /// picture draws a wheel where the other pitch had it.
    fn settle(&mut self, z: &mut f32, road: Road, lean: f32) {
        let up = (self.pitch.cos() * lean.cos()).max(0.25);
        let rise = self.half_wheelbase_u() * self.pitch.sin();
        for (i, road) in road.into_iter().enumerate() {
            if let Some(road) = road {
                let offset = if i == 0 { rise } else { -rise };
                *z = z.max(road - offset - up * (self.travel(i) - self.sag(i)));
            }
        }
        self.comp = self.compression(road, *z, up);
    }

    /// A clean landing at the pitch it flew in with: whole turns no longer count, and the springs
    /// and the nose take it up. `(lean, fall, speed)` at the touch-down.
    fn touch_down(&mut self, z: &mut f32, road: Road, (lean, fall, speed): (f32, f32, f32)) {
        self.pitch = self.grade + wrap_angle(self.pitch - self.grade);
        let retained = 1.0 - self.feel.landing_absorption;
        let road_vz = speed * self.grade.tan();
        if retained < 1.0 {
            self.vz = road_vz + (self.vz - road_vz) * retained;
        }
        self.pitch_rate = self.landed_spin(retained);
        self.settle(z, road, lean);
        self.land_nose(fall);
    }

    /// The spin left after a clean landing. One a mod made faster than the engine's own leaves no
    /// more than that does.
    fn landed_spin(&self, retained: f32) -> f32 {
        0.25 * retained * self.pitch_rate.clamp(-AIR_MAX_PITCH_RATE, AIR_MAX_PITCH_RATE)
    }

    /// Takes up a clean landing: an end still up falls, and a level landing dips with its weight.
    fn land_nose(&mut self, fall_speed: f32) {
        let off = self.pitch - self.grade;
        self.nod = if off.abs() > NOSE_FALL_FROM {
            Some(Nod { side: off.signum(), rate: 0.0, landed: false })
        } else {
            let kick = NOSE_LANDING_KICK * ((fall_speed - 300.0) / 700.0).clamp(0.0, 1.0);
            (kick > 0.0).then_some(Nod { side: 1.0, rate: -kick, landed: true })
        };
    }

    /// One substep of a landing's nod, turning about the wheel already on the road.
    fn nod_step(&mut self, mut nod: Nod, z: &mut f32, h: f32) {
        let off = (self.pitch - self.grade) * nod.side;
        nod.rate += if nod.landed {
            let [w, damping] = if nod.rate < 0.0 { NOSE_GIVE_IN } else { NOSE_GIVE_OUT };
            (-w * w * off - 2.0 * damping * w * nod.rate) * h
        } else {
            -NOSE_FALL_ACCEL * h
        };
        let mut next = off + nod.rate * h;
        nod.landed |= next <= 0.0;
        if next < -NOSE_GIVE_MOST {
            next = -NOSE_GIVE_MOST;
            nod.rate = 0.0;
        }
        let done = nod.landed && next.abs() < 0.003 && nod.rate.abs() < 0.05;
        if done {
            (next, nod.rate) = (0.0, 0.0);
        }
        let old = self.pitch;
        self.pitch = self.grade + next * nod.side;
        self.pitch_rate = nod.rate * nod.side;
        *z += nod.side * self.half_wheelbase_u() * (self.pitch.sin() - old.sin());
        self.nod = (!done).then_some(nod);
    }

    fn step(&mut self, z: &mut f32, road: Road, lean: f32, gravity: f32, dt: f32) {
        let _ = self.step_with_pitch(
            z,
            road,
            PitchInput {
                lean,
                top_speed: MAX_SPEED,
                ..default()
            },
            gravity,
            dt,
        );
    }

    /// Set a bike that was on the road back onto it, where the road has gone from under both
    /// wheels by no more than the snap takes up.
    fn snap_to_road(&mut self, z: &mut f32, road: Road, speed: f32, up: f32, span: f32) {
        let [Some(f), Some(r)] = road else {
            return;
        };
        let rise = self.half_wheelbase_u() * self.pitch.sin();
        let need = |h: f32, axle: f32, sag: f32| -(sag + (h - axle) / up) * up;
        let gap = need(f, *z + rise, self.sag(0)).min(need(r, *z - rise, self.sag(1)));
        let reach = 1.0 + self.feel.rough_absorption;
        let grade = (f - r).atan2(span);
        let road_vz_now = speed * grade.tan();
        let follows = self.feel.rough_absorption > 0.0 && self.vz <= STICK_RISE;
        if gap > 0.0
            && gap <= SNAP_MAX_GAP * reach
            && grade.abs() <= MAX_GRADE_ANGLE
            && (follows || self.vz - road_vz_now <= SNAP_MAX_DV * reach)
        {
            *z -= gap + 0.01;
            self.vz = self.vz.min(road_vz_now);
            self.comp = self.compression(road, *z, up);
        }
    }

    fn step_with_pitch(
        &mut self,
        z: &mut f32,
        road: Road,
        input: PitchInput,
        gravity: f32,
        dt: f32,
    ) -> PitchStepOutcome {
        let dt = dt.clamp(0.0, MAX_DT);
        let half_wb_u = self.half_wheelbase_u();
        let g_m = (gravity / UNITS_PER_M).max(0.1);
        let up = (self.pitch.cos() * input.lean.cos()).max(0.25);
        let was_grounded = !self.airborne();
        self.comp = self.compression(road, *z, up);
        let span = (2.0 * half_wb_u * self.pitch.cos()).max(1.0);
        // A road falling away at speed is out of both springs' reach by the next step. A bike
        // that soaks up rough ground is set back on it before the grade and the nose are worked
        // out, else it counts as in the air for both and rides down with its front wheel up.
        if was_grounded && self.airborne() && self.feel.rough_absorption > 0.0 {
            self.snap_to_road(z, road, input.speed, up, span);
        }
        if !self.airborne() {
            if let [Some(f), Some(r)] = road {
                let grade = (f - r).atan2(span);
                // A ledge is not a ramp. Keep the last supported grade across a gap.
                if grade.abs() <= MAX_GRADE_ANGLE {
                    let one_wheel = self.comp[0] == 0.0
                        || self.comp[1] == 0.0
                        || self.pitch_mode != PitchMode::Grounded;
                    if one_wheel {
                        let blend = 1.0 - (-dt / GRADE_SMOOTH_TAU).exp();
                        self.grade += (grade - self.grade) * blend;
                    } else {
                        let tau = GRADE_SMOOTH_TAU * self.feel.rough_absorption;
                        if tau > 0.0 {
                            self.grade += (grade - self.grade) * (1.0 - (-dt / tau).exp());
                        } else {
                            self.grade = grade;
                        }
                    }
                }
            }
        }

        let d_rear = self.d_rear(input.weight_shift);
        let d_front = self.d_front(input.weight_shift);
        let i_rear = TOTAL_MASS * (COM_HEIGHT * COM_HEIGHT + d_rear * d_rear) + PITCH_INERTIA_EXTRA;
        let i_front =
            TOTAL_MASS * (COM_HEIGHT * COM_HEIGHT + d_front * d_front) + PITCH_INERTIA_EXTRA;
        let wheelie_bal = d_rear.atan2(COM_HEIGHT);
        let stoppie_bal = d_front.atan2(COM_HEIGHT);
        // [owner-feel] Flip only clearly past the neutral balance, whatever the weight shift.
        let fall = self.handling.fall;
        let wheelie_flip = if fall > 0.0 {
            self.grade + fall
        } else {
            self.wheelie_balance(0.0).max(wheelie_bal) + FLIP_MARGIN
        };
        let stoppie_flip = if fall > 0.0 {
            fall - self.grade
        } else {
            self.stoppie_balance(0.0).max(stoppie_bal) + FLIP_MARGIN
        };
        let mut shift = input.weight_shift.clamp(-1.0, 1.0);
        // A stick held back for a wheelie would spin the bike over as soon as a crest lifts it.
        let held = shift.abs() >= AIR_PITCH_RELEASE_DEADZONE;
        let flying = input.flying || self.airborne();
        if !flying {
            self.carried = self.handling.air > 0.0 && held;
        } else if !held {
            self.carried = false;
        } else if self.carried {
            shift = 0.0;
        }

        let v = input.speed.max(0.0);
        let top = input.top_speed.max(1.0);
        let gas = input.gas.clamp(0.0, 1.0);
        let brake = input.brake.clamp(0.0, 1.0);
        let drive_force = if input.speed >= 0.0 && gas > 0.0 && brake == 0.0 {
            let curve = (1.0 - (v / top).clamp(0.0, 1.0).powi(2)).max(WHEELIE_TOP_SPEED_FLOOR);
            // Meter drive progressively near closed throttle for fine balance corrections.
            let curve = curve.min(gas / WHEELIE_FEATHER_THROTTLE);
            let mut boost = 1.0_f32;
            if gas >= WHEELIE_HARD_THROTTLE && v < WHEELIE_LOW_SPEED {
                boost = boost.max(WHEELIE_LOW_BOOST);
            }
            if input.clutch_pop {
                boost = boost.max(CLUTCH_POP_BOOST);
            }
            TOTAL_MASS * gas * DRIVE_FORCE_SCALE * (ACCEL / UNITS_PER_M) * curve * boost
        } else {
            0.0
        };
        let handling = self.handling;
        let stunt = handling.lift > 0.0;
        let upright = input.lean.abs() < STUNT_STEER_LEAN;
        let (stunt_lean, stunt_hold) = if input.speed > STUNT_FAST_SPEED {
            (STUNT_FAST_LEAN, STUNT_FAST_HOLD)
        } else {
            (STUNT_LEAN, STUNT_HOLD)
        };
        let pulled = stunt && upright && !flying && gas >= WHEELIE_HARD_THROTTLE && shift <= -stunt_lean;
        self.stunt_held = if pulled { self.stunt_held + dt } else { 0.0 };
        let stoppie_from = if stunt { STOPPIE_LONG_SPEED } else { STOPPIE_MIN_SPEED };
        let stoppie_brake_force = if brake >= STOPPIE_HARD_BRAKE && input.speed > stoppie_from
        {
            TOTAL_MASS * brake * FRONT_BRAKE_SHARE * (BRAKE_DECEL / UNITS_PER_M)
        } else {
            0.0
        };
        let rear_brake_pull = if brake > 0.0 && input.speed >= 0.0 {
            TOTAL_MASS * brake * (BRAKE_DECEL / UNITS_PER_M) * 0.45 * COM_HEIGHT
        } else {
            0.0
        };

        let wheelie_torque = |phi: f32| -> f32 {
            let (sp, cp) = phi.sin_cos();
            let x_com = d_rear * cp - COM_HEIGHT * sp;
            let z_com = (d_rear * sp + COM_HEIGHT * cp).max(0.1);
            // S can only add lift under power. W can always settle an unloaded front.
            let load = if drive_force > 0.0 { gas } else { 0.0 };
            let rider = shift.max(0.0) + shift.min(0.0) * load;
            drive_force * z_com * (1.0 - shift.max(0.0))
                - TOTAL_MASS * g_m * x_com
                - rear_brake_pull
                - rider * WEIGHT_SHIFT_PITCH_TORQUE
        };
        let stoppie_torque_theta = |theta: f32| -> f32 {
            let (st, ct) = theta.sin_cos();
            let x_com = d_front * ct - COM_HEIGHT * st;
            let z_com = (d_front * st + COM_HEIGHT * ct).max(0.1);
            // Mirror the control at the front pivot. S unloads the braking moment.
            let load = if stoppie_brake_force > 0.0 { brake } else { 0.0 };
            let rider = shift.min(0.0) + shift.max(0.0) * load;
            stoppie_brake_force * z_com * (1.0 + shift.min(0.0))
                - TOTAL_MASS * g_m * x_com
                + rider * WEIGHT_SHIFT_PITCH_TORQUE
        };
        let weight_back = shift <= -WHEELIE_LIFT_WEIGHT_BACK;
        let lift_allowed = drive_force > 0.0
            && v < top
            && if stunt {
                self.stunt_held >= stunt_hold || (input.clutch_pop && weight_back)
            } else {
                input.clutch_pop || (gas >= WHEELIE_HARD_THROTTLE && weight_back)
            };

        // Ease off the lifting moment as the rider approaches a sustainable angle.
        // Leave stronger restoring moments from gravity or opposite lean intact.
        let hold = |angle: f32, rate: f32| 36.0 * (RIDER_HOLD_ANGLE - angle) - 12.0 * rate;

        let steps = (dt * 240.0).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        let mut outcome = PitchStepOutcome::default();
        if flying {
            self.pitch_mode = PitchMode::Grounded;
            self.peak_rel_pitch = 0.0;
            self.nod = None;
            let share = handling.air;
            let released = shift.abs() < AIR_PITCH_RELEASE_DEADZONE;
            // A mod's own air handling: the throttle alone turns nothing, and a spin keeps going.
            let throttle = if share > 0.0 && released { 0.0 } else { gas };
            let pitch_accel = (-shift * AIR_PITCH_ACCEL * self.feel.air_pitch
                + throttle * AIR_GYRO_GAS_ACCEL
                - brake * AIR_GYRO_BRAKE_ACCEL)
                * if share > 0.0 { share } else { 1.0 };
            let damping = if released && share <= 0.0 {
                AIR_PITCH_RELEASE_DAMPING
            } else {
                AIR_PITCH_DAMPING
            };
            let most = AIR_MAX_PITCH_RATE * if share > 0.0 { share } else { 1.0 };
            for _ in 0..steps {
                self.pitch_rate = (self.pitch_rate + pitch_accel * h) * (-damping * h).exp();
                self.pitch_rate = self.pitch_rate.clamp(-most, most);
                self.pitch += self.pitch_rate * h;
            }
        } else {
            for _ in 0..steps {
                let old_pitch = self.pitch;
                match self.pitch_mode {
                    PitchMode::Grounded => {
                        let tw = if road[1].is_some() && lift_allowed {
                            if stunt {
                                self.pitch = self.pitch.max(self.grade);
                                self.pitch_rate = self.pitch_rate.max(0.0);
                                1.0
                            } else {
                                wheelie_torque(self.pitch)
                            }
                        } else {
                            -1.0
                        };
                        // A landing's nose settles before the brake may hold the rear up.
                        let settling = stunt && self.nod.is_some();
                        let ts = if road[0].is_some() && stoppie_brake_force > 0.0 && !settling {
                            stoppie_torque_theta(-self.pitch)
                        } else {
                            -1.0
                        };
                        if tw > 0.0 {
                            static ON: std::sync::Once = std::sync::Once::new();
                            ON.call_once(|| info!("mod ride: wheelie dynamics on"));
                            self.pitch_mode = PitchMode::Wheelie;
                            self.peak_rel_pitch = 0.0;
                            self.nod = None;
                            let alpha = (tw / i_rear) - PITCH_DAMPING * self.pitch_rate;
                            self.pitch_rate += alpha * h;
                            self.pitch += self.pitch_rate * h;
                            self.peak_rel_pitch = self.peak_rel_pitch.max(self.rel_pitch().abs());
                            *z += half_wb_u * (self.pitch.sin() - old_pitch.sin());
                        } else if ts > 0.0 {
                            static ON: std::sync::Once = std::sync::Once::new();
                            ON.call_once(|| info!("mod ride: wheelie dynamics on"));
                            self.pitch_mode = PitchMode::Stoppie;
                            self.peak_rel_pitch = 0.0;
                            self.nod = None;
                            let alpha = -(ts / i_front) - PITCH_DAMPING * self.pitch_rate;
                            self.pitch_rate += alpha * h;
                            self.pitch += self.pitch_rate * h;
                            self.peak_rel_pitch = self.peak_rel_pitch.max(self.rel_pitch().abs());
                            *z -= half_wb_u * (self.pitch.sin() - old_pitch.sin());
                        } else if let Some(nod) = self.nod {
                            self.nod_step(nod, z, h);
                        } else {
                            // [owner-feel] Gas without a launch input only squats the rear.
                            let squat = if drive_force > 0.0 && road[1].is_some() {
                                let hold = TOTAL_MASS * g_m * d_rear;
                                ACCEL_SQUAT * (drive_force * COM_HEIGHT / hold).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let target = self.grade + squat;
                            let next =
                                self.pitch + (target - self.pitch) * (1.0 - (-14.0 * h).exp());
                            self.pitch_rate = if h > 0.0 { (next - self.pitch) / h } else { 0.0 };
                            self.pitch = next;
                        }
                    }
                    PitchMode::Wheelie => {
                        let tw = wheelie_torque(self.pitch);
                        let mut alpha = (tw / i_rear) - PITCH_DAMPING * self.pitch_rate;
                        let lift = self.rel_pitch();
                        if stunt {
                            let power = drive_force > 0.0 && gas >= WHEELIE_FEATHER_THROTTLE;
                            let balance = self.wheelie_balance(0.0);
                            let want = handling.wheelie_rate(power, -shift, lift, balance);
                            alpha = STUNT_RESPONSE * (want - self.pitch_rate);
                        } else if weight_back && drive_force > 0.0 && gas >= WHEELIE_HARD_THROTTLE {
                            alpha = alpha.min(hold(lift, self.pitch_rate));
                        } else if v >= 0.75 * top
                            && gas >= WHEELIE_HARD_THROTTLE
                            && drive_force > 0.0
                            && input.weight_shift.abs() < 0.25
                            && lift > PITCH_UP_THRESHOLD
                            && lift < 32_f32.to_radians()
                        {
                            // Preserve neutral clutch/console lifts near the limiter.
                            let target = gas * CONSOLE_WHEELIE_DEG.to_radians();
                            let carry = 16.0 * (target - lift) - 8.0 * self.pitch_rate;
                            // Limit overshoot as well as resisting nose-down torque.
                            alpha = carry.clamp(-6.0, 4.0);
                        }
                        self.pitch_rate += alpha * h;
                        self.pitch += self.pitch_rate * h;
                        if self.pitch <= self.grade {
                            let signed_rate = self.pitch_rate;
                            let impact_rate = (-signed_rate).max(0.0);
                            let came_from_up = self.peak_rel_pitch > PITCH_UP_THRESHOLD;
                            self.pitch = self.grade;
                            *z += half_wb_u * (self.pitch.sin() - old_pitch.sin());
                            self.pitch_mode = PitchMode::Grounded;
                            self.pitch_rate = 0.0;
                            self.peak_rel_pitch = 0.0;
                            if came_from_up || impact_rate > LAND_SOFT_PITCH_RATE {
                                outcome.landing_rate = outcome.landing_rate.max(impact_rate);
                                outcome.landing_signed_rate = signed_rate;
                                if (came_from_up && input.lean.abs() > LAND_CRASH_LEAN)
                                    || impact_rate > LAND_CRASH_PITCH_RATE
                                {
                                    outcome.landing_crash = true;
                                } else if impact_rate > LAND_SOFT_PITCH_RATE {
                                    outcome.landing_kick =
                                        outcome.landing_kick.max(impact_rate * half_wb_u);
                                    self.vz -= 0.5 * impact_rate * half_wb_u;
                                }
                            }
                            break;
                        }
                        self.peak_rel_pitch = self.peak_rel_pitch.max(self.rel_pitch().abs());
                        *z += half_wb_u * (self.pitch.sin() - old_pitch.sin());
                        if self.pitch > wheelie_flip {
                            outcome.flip = Some(FlipKind::Wheelie);
                            break;
                        }
                    }
                    PitchMode::Stoppie => {
                        let ts = stoppie_torque_theta(-self.pitch);
                        let mut alpha = -(ts / i_front) - PITCH_DAMPING * self.pitch_rate;
                        if stunt && (stoppie_brake_force > 0.0 || v < STOPPIE_END_SPEED[0]) {
                            // The rear comes well up and stays: neither the brake nor the stop
                            // tips it over.
                            let most = self.stoppie_most(shift, v);
                            let held = 36.0 * (most + self.rel_pitch()) + 12.0 * self.pitch_rate;
                            alpha = alpha.max(-held);
                        } else if shift > 0.0 && stoppie_brake_force > 0.0 {
                            alpha = alpha.max(-hold(-self.rel_pitch(), -self.pitch_rate));
                        }
                        self.pitch_rate += alpha * h;
                        self.pitch += self.pitch_rate * h;
                        if self.pitch >= self.grade {
                            let signed_rate = self.pitch_rate;
                            let impact_rate = signed_rate.max(0.0);
                            let came_from_up = self.peak_rel_pitch > PITCH_UP_THRESHOLD;
                            self.pitch = self.grade;
                            *z -= half_wb_u * (self.pitch.sin() - old_pitch.sin());
                            self.pitch_mode = PitchMode::Grounded;
                            self.pitch_rate = 0.0;
                            self.peak_rel_pitch = 0.0;
                            if came_from_up || impact_rate > LAND_SOFT_PITCH_RATE {
                                outcome.landing_rate = outcome.landing_rate.max(impact_rate);
                                outcome.landing_signed_rate = signed_rate;
                                if (came_from_up && input.lean.abs() > LAND_CRASH_LEAN)
                                    || impact_rate > LAND_CRASH_PITCH_RATE
                                {
                                    outcome.landing_crash = true;
                                } else if impact_rate > LAND_SOFT_PITCH_RATE {
                                    outcome.landing_kick =
                                        outcome.landing_kick.max(impact_rate * half_wb_u);
                                    self.vz -= 0.5 * impact_rate * half_wb_u;
                                }
                            }
                            break;
                        }
                        self.peak_rel_pitch = self.peak_rel_pitch.max(self.rel_pitch().abs());
                        *z -= half_wb_u * (self.pitch.sin() - old_pitch.sin());
                        if -self.pitch > stoppie_flip {
                            outcome.flip = Some(FlipKind::Stoppie);
                            break;
                        }
                    }
                }
            }
        }

        let min_z = *z - STEP_HEIGHT;
        let up = (self.pitch.cos() * input.lean.cos()).max(0.25);
        let rise = half_wb_u * self.pitch.sin();
        // The hard stops cap penetration even on a high-speed landing.
        let mut floor = f32::NEG_INFINITY;
        for (i, h_road) in road.into_iter().enumerate() {
            if let Some(h_road) = h_road {
                let offset = if i == 0 { rise } else { -rise };
                floor = floor.max(h_road - offset - up * (self.travel(i) - self.sag(i)));
            }
        }
        // Each spring supports half the total bike + rider mass statically (k/m = g/(2*sag)),
        // so lifting one wheel doubles the load and compresses the loaded wheel naturally.
        // Damp road-relative velocity along the shock axis (comp_dot = -rel_vz / up) so `up`
        // cancels on projection and steady slopes do not load the damper onto the bump stop.
        let road_vz = if self.airborne() {
            0.0
        } else {
            input.speed * self.grade.tan()
        };
        // The rays read the road where the step ends. Climbing, it was lower when the step began:
        // held there, the springs push against road the bike has not reached, and after a hop on
        // a steep road it never settles again. So the road comes up under the wheels in the step.
        // Not on one wheel: a wheelie's feel was tuned on the road held still.
        let climb = if self.pitch_mode == PitchMode::Grounded { road_vz.max(0.0) } else { 0.0 };
        for step in 0..steps {
            let below = climb * (steps - step) as f32 * h;
            let comp = self.compression(road.map(|r| r.map(|r| r - below)), *z, up);
            // [owner-feel 12-17] Heavier fall with both wheels off the ground, so jumps land
            // instead of floating.
            let mut accel = if comp == [0.0; 2] {
                -gravity * AIR_GRAVITY_SCALE * self.feel.air_gravity
            } else {
                -gravity
            };
            let rel_vz = self.vz - road_vz;
            for (i, &c) in comp.iter().enumerate() {
                if c > 0.0 {
                    let k = gravity / self.sag(i);
                    let damping = SUSPENSION_DAMPING * self.feel.damping;
                    let force = k * c - damping * k.sqrt() * rel_vz / up;
                    accel += 0.5 * up * force.max(0.0);
                }
            }
            self.vz += accel * h;
            *z += self.vz * h;
            let floor = floor - (below - climb * h);
            if *z < floor {
                *z = floor;
                self.vz = self.vz.max(road_vz);
            }
        }
        *z = z.max(min_z).max(floor);
        self.comp = self.compression(road, *z, up);
        if was_grounded && self.airborne() {
            self.snap_to_road(z, road, input.speed, up, span);
        }
        outcome
    }
}

/// What the bike rides through: what the rider's character passes, plus small
/// transparent references (plants) [design]. On-foot collision is left as it is.
fn bike_ignores(character: fnv_phys::layers::LayerSet) -> fnv_phys::layers::LayerSet {
    let mut layers = character;
    layers.insert(fnv_phys::layers::TRANSPARENT_SMALL);
    layers
}

fn road_filter(phys: &PhysState, bike: Option<u32>) -> fnv_phys::Filter {
    let mut filter = fnv_phys::Filter {
        no_dynamic: true,
        no_actors: true,
        exclude_layers: bike_ignores(fnv_phys::layers::character_ignores())
            .union(fnv_phys::layers::actor_volumes()),
        ..default()
    };
    filter.exclude.extend(bike.map(fnv_phys::Key::Ref));
    if let Some(c) = &phys.player {
        filter.exclude.push(c.key());
    }
    filter
}

// [design] Retain 96% of tangent speed and reflect 15% of normal speed.
const RESTITUTION: f32 = 0.15;
const SLIDE_RETENTION: f32 = 0.96;

// [design] Crash thresholds and throw dynamics, in game units (70/m), radians and seconds.
// [owner-feel 12-17] Was 450 (~6.4 m/s): slow knocks keep the rider on, fast hits still throw.
const CRASH_IMPACT_SPEED: f32 = 700.0;
/// [design] Havok mass of a bike with its rider, for what running into loose things costs it.
const LADEN_BIKE_MASS: f32 = 300.0;
/// [design] A loose thing throws the rider only from a third of that.
const LOOSE_THROWS: f32 = LADEN_BIKE_MASS / 3.0;
/// [design] From this mass a loose thing is felt through the bars.
const LOOSE_FELT: f32 = 20.0;
/// [design] What a struck thing gets: a little more than momentum alone, some of it upward.
const LOOSE_BOUNCE: f32 = 0.3;
const LOOSE_LIFT: f32 = 0.25;
const LOOSE_MOST_SPEED: f32 = 2600.0;
const LOOSE_HITS: usize = 32;

/// A bike closing at `closing` u/s on a loose thing of `mass`: the speed the bike loses
/// (momentum) and the speed the thing gets.
fn loose_hit(closing: f32, mass: f32) -> (f32, f32) {
    let share = closing.max(0.0) / (LADEN_BIKE_MASS + mass);
    (share * mass, share * LADEN_BIKE_MASS * (1.0 + LOOSE_BOUNCE))
}
const CRASH_FALL_SPEED: f32 = 900.0;
/// [owner-feel 12-17] A landing on both wheels at the right angle survives a much harder
/// fall than a sloppy one: the owner's clip threw him at 1089 u/s from a dead-level landing
/// (pitch 0.3 deg). 1800 u/s is ~26 m/s, a big cliff.
const CLEAN_LAND_MAX_FALL: f32 = 1800.0;
// [owner-feel 12-17] Softer throw (was 150-250 up, 3.5-8 spin, 3000 cap): "less ragdoll force".
const CRASH_PITCH_UP_MIN: f32 = 80.0;
const CRASH_PITCH_UP_MAX: f32 = 150.0;
const CRASH_PITCH_SPIN_MIN: f32 = 2.0;
const CRASH_PITCH_SPIN_MAX: f32 = 4.5;
const CRASH_SCALE_SPAN: f32 = 450.0;
const CRASH_MAX_SPEED: f32 = 2000.0;
const TIP_TIME: f32 = 0.4;
const TIP_ANGLE: f32 = 78_f32.to_radians();
// [design] A parked bike rests on its side stand, leaning this far to the left (owner
// 12-17: "bikes should have bike stands when not on them").
// Positive lean tips toward local -Z, the rider's left (bike_rotation applies rot_x(-lean)).
const STAND_LEAN: f32 = 9_f32.to_radians();
// [design] The stand swings down and the bike settles onto it in about a third of a second.
const STAND_LEAN_RATE: f32 = 9_f32.to_radians() / 0.35;
// [design] Getting on and off, the bike goes between the stand's lean and the rider's over this long,
// seconds, and the bars come straight with it: the rider's hands are on them all the way.
const SETTLE_TIME: f32 = 0.6;
/// [design] A bike leaning further than this (radians) when someone gets on lies on the ground. A
/// mod's [`RideRise`] stands it up over time, and it takes no controls until it is up.
const LYING_LEAN: f32 = 0.6;
// [design] The stand leg swings this far up (about its node's local Z) to fold while
// riding or once the bike is knocked over, and back down when parked.
const STAND_FOLD_ANGLE: f32 = 95_f32.to_radians();
const STAND_SWING_RATE: f32 = STAND_FOLD_ANGLE / 0.3;
// [design] How upright a bike still is (the height of its up axis) at 45 degrees over.
pub const STAND_LYING_UP: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// How far the side stand is folded, `0` deployed to `1` folded, stepped toward
/// `folded` at the swing rate.
fn step_stand_fold(current: f32, folded: bool, dt: f32) -> f32 {
    let target = if folded { 1.0 } else { 0.0 };
    let step = STAND_SWING_RATE / STAND_FOLD_ANGLE * dt.max(0.0);
    current + (target - current).clamp(-step, step)
}

/// Folds the side stand up while the bike is ridden or lies knocked over and swings
/// it down onto the ground when parked.
fn animate_stand(
    time: Option<Res<Time>>,
    ride: Res<RideToggle>,
    meshes: Query<(Entity, &RideMesh)>,
    mut nodes: Query<&mut Transform, Without<RideMesh>>,
    mut fold: Local<std::collections::HashMap<Entity, f32>>,
) {
    let Some(time) = time else { return };
    let dt = time.delta_secs();
    fold.retain(|root, _| meshes.contains(*root));
    for (root, mesh) in &meshes {
        let Some((leg, rest)) = mesh.stand else { continue };
        let folded = ride.mounted.as_ref().is_some_and(|m| m.root == root)
            || ride.downed.contains_key(&root)
            || !ride.parked.contains_key(&root)
            || ride.remote_bikes.contains_key(&root)
            || ride.stand_up_elsewhere.contains(&root);
        let f = fold.entry(root).or_insert(if folded { 1.0 } else { 0.0 });
        *f = step_stand_fold(*f, folded, dt);
        if let Ok(mut tf) = nodes.get_mut(leg) {
            tf.rotation = rest.rotation * Quat::from_rotation_z(STAND_FOLD_ANGLE * *f);
        }
    }
}
// [design] A vehicle hitting a parked bike faster than this folds the stand and the bike
// goes over (owner: "they can fold in if the bike is hit hard enough"); slower nudges
// leave it standing. 3 m/s.
const STAND_FOLD_SPEED: f32 = 3.0 * UNITS_PER_M;
// [design] How close (game units) a vehicle's chassis box must come to the bike's
// middle to count as hitting it.
const STAND_HIT_REACH: f32 = 40.0;
// [design] The reach grows by this much of the vehicle's travel, so the fold is seen
// before the bike's collision box stops the vehicle dead.
const STAND_HIT_LOOKAHEAD_S: f32 = 0.12;
// [design] Share of the vehicle's velocity the bike takes as it goes over.
const STAND_SHOVE_SHARE: f32 = 0.6;

/// The slide speed, slip and tip side of a parked bike knocked over by a vehicle moving
/// at `vehicle_vel` (game space), as [`knock_bike_shove`] does for a blow.
fn stand_fold_shove(yaw: f32, vehicle_vel: Vec3) -> (f32, f32, f32) {
    let forward = Quat::from_rotation_z(yaw) * Vec3::X;
    let v = vehicle_vel.with_z(0.0) * STAND_SHOVE_SHARE;
    let speed = v.length();
    let slip = if speed > 1e-3 { wrap_angle(v.y.atan2(v.x) - yaw) } else { 0.0 };
    let left = Vec3::Z.cross(forward);
    let side = if v.dot(left) >= 0.0 { 1.0 } else { -1.0 };
    (speed, slip, side)
}

/// Whether a vehicle at `vehicle_vel` touching the bike folds its stand.
fn stand_folds(vehicle_vel: Vec3) -> bool {
    vehicle_vel.with_z(0.0).length() > STAND_FOLD_SPEED
}
const SLIDE_DECEL: f32 = 600.0;
const WHEEL_SPIN_DECEL: f32 = 450.0;
const DOWNED_RAGDOLL_PUSH_CAP: f32 = 250.0;
const DOWNED_RAGDOLL_PUSH_MIN_SPEED: f32 = 30.0;
const DOWNED_TIP_STEP_DEG: f32 = 2.0;

fn normal_loss(velocity: Vec3, normal: [f32; 3]) -> f32 {
    // [owner-feel 12-17] Sloped faces (rocks, banks) deflect the bike more than a wall
    // stops it: scale the loss down by how far the face tilts up (owner's 74 deg rock face
    // at 1021 u/s threw him).
    let slope = (1.0 - normal[2].clamp(0.0, 1.0)).powi(2);
    slope * normal_loss_flat(velocity, normal)
}

fn normal_loss_flat(velocity: Vec3, normal: [f32; 3]) -> f32 {
    let n = Vec3::from_array(normal)
        .with_z(0.0)
        .try_normalize()
        .unwrap_or_else(|| -velocity.normalize_or_zero());
    (-velocity.dot(n)).max(0.0)
}

fn crash_trigger(impact_normal_loss: f32, fall_speed: f32) -> Option<f32> {
    let hit = (impact_normal_loss >= CRASH_IMPACT_SPEED).then_some(impact_normal_loss);
    let fall = (fall_speed > CRASH_FALL_SPEED).then_some(fall_speed);
    match (hit, fall) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

// [design] Tip onto the side the bike was leaning toward, or left (+1) when upright.
fn tip_side(lean: f32) -> f32 {
    if lean < -1e-4 {
        -1.0
    } else {
        1.0
    }
}

fn bike_horizontal_velocity(yaw: f32, slip: f32, speed: f32, flight_yaw: Option<f32>) -> Vec3 {
    if let Some(heading) = flight_yaw {
        Vec3::new(heading.cos(), heading.sin(), 0.0) * speed
    } else {
        Quat::from_rotation_z(yaw + slip) * Vec3::X * speed
    }
}

fn bike_angular_velocity(yaw: f32, yaw_rate: f32, lean_rate: f32, pitch_rate: f32) -> Vec3 {
    let forward = Quat::from_rotation_z(yaw) * Vec3::X;
    let right = Quat::from_rotation_z(yaw) * Vec3::NEG_Y;
    // Positive yaw turns about game +Z, positive lean tilts left (-forward), positive pitch raises nose (+right).
    Vec3::Z * yaw_rate - forward * lean_rate + right * pitch_rate
}

// [design] Equivalent free-fall height for impact speed v under gravity g (v² / 2g),
// passed straight into the game's fall-damage rule (`crate::falls::Fell`).
/// [owner-feel 12-17] Crash damage was the full free-fall equivalent of the speed lost
/// (a 27 m/s wipeout = a 38 m fall = instant death). Now it ramps from nothing at
/// `CRASH_IMPACT_SPEED` to `CRASH_DAMAGE_MAX` hit points at `CRASH_DAMAGE_FULL_SPEED`, then
/// is handed to the game's fall rule as the height that deals exactly that much.
const CRASH_DAMAGE_MAX: f32 = 60.0;
const CRASH_DAMAGE_FULL_SPEED: f32 = 2000.0;

/// The speed a crash on landing hurts the rider for when a mod set the bike's crash limits: only
/// the way it went along the ground. What the drop itself costs is that mod's
/// (`GetRideLandingSpeed`); counted here too, the rider paid for one drop twice.
fn landing_hurts(went: Vec3) -> f32 {
    went.truncate().length()
}

fn crash_fall_height(lost: f32) -> f32 {
    if !lost.is_finite() {
        return 0.0;
    }
    let share = ((lost - CRASH_IMPACT_SPEED) / (CRASH_DAMAGE_FULL_SPEED - CRASH_IMPACT_SPEED))
        .clamp(0.0, 1.0);
    let damage = CRASH_DAMAGE_MAX * share;
    if damage <= 0.0 {
        return 0.0;
    }
    let rules = crate::falls::FallRules::default();
    rules.min + (damage / rules.mult).powf(1.0 / rules.exponent)
}

#[cfg_attr(not(test), allow(dead_code))]
fn equivalent_fall_height(speed: f32, gravity: f32) -> f32 {
    if !speed.is_finite() || speed <= 0.0 || !gravity.is_finite() || gravity <= 0.0 {
        return 0.0;
    }
    speed * speed / (2.0 * gravity)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CrashKind {
    Impact,
    Flip(FlipKind),
    Knock(RideKnock),
}

/// What knocked the rider off: a melee blow or an explosion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnockKind {
    Collision,
    Melee,
    Explosion,
}

impl KnockKind {
    fn name(self) -> &'static str {
        match self {
            KnockKind::Collision => "collision",
            KnockKind::Melee => "melee",
            KnockKind::Explosion => "explosion",
        }
    }
}

/// A hit on the player that may throw them off the bike (queued by `crate::combat` in
/// `HitFeedback::ride_knocks`, read by [`knock_off`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideKnock {
    pub kind: KnockKind,
    /// The way the hit pushes (game space): away from the attacker or the blast centre.
    pub dir: [f32; 3],
    /// Melee: the blow's damage (power attacks scaled up); explosion: the EXPL force.
    pub force: f32,
    /// Melee: a power attack or a blow from a large creature.
    pub heavy: bool,
    /// Explosion: the vanilla knockdown rule would lay the player down.
    pub knockdown: bool,
    /// Actual power attack, independent of creature size.
    pub power_attack: bool,
    /// Blast damage after distance falloff, and distance to the nearest body part.
    pub blast: Option<(f32, f32)>,
}

// [design] A melee blow this strong throws the rider off; weaker ones (and every shot) do not.
pub const KNOCK_MELEE_DAMAGE: f32 = 15.0;
// [design] A creature blow at least this strong counts as a large creature's
// (deathclaw, giant radscorpion...): no body size reaches the combat code.
pub const KNOCK_LARGE_CREATURE_DAMAGE: f32 = 25.0;
// [design] The rider's throw: horizontal and upward speed (u/s) from a base plus a share
// of the force, capped. Explosions launch higher than blows, but a frag grenade lifts the
// rider about a metre, not onto a roof.
const KNOCK_MELEE_BASE: f32 = 260.0;
const KNOCK_MELEE_PER_FORCE: f32 = 6.0;
const KNOCK_MELEE_MAX: f32 = 700.0;
const KNOCK_MELEE_UP: f32 = 140.0;
const KNOCK_MELEE_UP_PER_FORCE: f32 = 1.5;
const KNOCK_BLAST_BASE: f32 = 300.0;
const KNOCK_BLAST_PER_FORCE: f32 = 0.25;
const KNOCK_BLAST_MAX: f32 = 1400.0;
const KNOCK_BLAST_UP: f32 = 200.0;
const KNOCK_BLAST_UP_PER_FORCE: f32 = 0.2;
const KNOCK_UP_MAX: f32 = 1000.0;
// [design] Tumble away from the hit, rad/s; and the share of the rider's push the bike gets.
const KNOCK_SPIN: f32 = 5.0;
const KNOCK_BIKE_SHARE: f32 = 0.5;
// [design] At most this many knocks wait for the ride (none read them with the mod off): a frame's
// worth of explosions, so that a chain of weak ones does not push out the one that throws.
pub const RIDE_KNOCKS_KEPT: usize = 64;

impl RideKnock {
    /// Whether this hit throws a mounted rider off.
    pub fn knocks_off(&self) -> bool {
        match self.kind {
            KnockKind::Collision => self.knockdown,
            KnockKind::Melee => melee_knocks_off(self.force, self.heavy),
            KnockKind::Explosion => self.knockdown && self.force.is_finite(),
        }
    }

    fn passes_limits(&self, t: CrashTolerance) -> bool {
        match self.kind {
            // Actor hit energy isn't a solid-wall contact.
            KnockKind::Collision => false,
            KnockKind::Melee => self.force.is_finite()
                && (self.force >= t.min_melee_damage
                    || (self.power_attack && self.force >= t.min_power_damage)),
            // The mod's limits stand in for the on-foot knockdown roll.
            KnockKind::Explosion => self.force.is_finite() && self.blast.is_some_and(|(damage, distance)| {
                damage.is_finite() && damage >= t.min_blast_damage
                    && (0.0..=t.max_blast_distance).contains(&distance)
            }),
        }
    }

    /// Unit horizontal push direction, if any.
    fn push_dir(&self) -> Option<Vec3> {
        Vec3::from_array(self.dir).with_z(0.0).try_normalize()
    }
}

/// A melee blow throws the rider off when heavy (power attack, large creature) or strong.
pub fn melee_knocks_off(damage: f32, heavy: bool) -> bool {
    heavy || (damage.is_finite() && damage >= KNOCK_MELEE_DAMAGE)
}

/// The push (u/s) a knock gives the rider on top of the bike's own motion.
fn knock_impulse(knock: &RideKnock, fallback: Vec3) -> Vec3 {
    let dir = knock.push_dir().unwrap_or(fallback);
    let force = if knock.force.is_finite() { knock.force.max(0.0) } else { 0.0 };
    let (h, up) = match knock.kind {
        KnockKind::Collision | KnockKind::Melee => (
            (KNOCK_MELEE_BASE + KNOCK_MELEE_PER_FORCE * force).min(KNOCK_MELEE_MAX),
            KNOCK_MELEE_UP + KNOCK_MELEE_UP_PER_FORCE * force,
        ),
        KnockKind::Explosion => (
            (KNOCK_BLAST_BASE + KNOCK_BLAST_PER_FORCE * force).min(KNOCK_BLAST_MAX),
            KNOCK_BLAST_UP + KNOCK_BLAST_UP_PER_FORCE * force,
        ),
    };
    dir * h + Vec3::Z * up.min(KNOCK_UP_MAX)
}

fn knock_throw(
    bike_pos: Vec3,
    rider_pivot: Vec3,
    bike_linvel: Vec3,
    bike_angvel: Vec3,
    forward: Vec3,
    knock: &RideKnock,
) -> CrashKinematics {
    let fallback = forward.with_z(0.0).try_normalize().unwrap_or(Vec3::X);
    let impulse = knock_impulse(knock, fallback);
    let mut throw_vel = bike_linvel + bike_angvel.cross(rider_pivot - bike_pos) + impulse;
    if throw_vel.length() > CRASH_MAX_SPEED {
        throw_vel = throw_vel.clamp_length_max(CRASH_MAX_SPEED);
    }
    // Head goes over first, away from the hit (as `crash_throw`'s pitch about left-of-travel).
    let away = impulse.with_z(0.0).try_normalize().unwrap_or(fallback);
    let spin = Vec3::Z.cross(away) * KNOCK_SPIN;
    CrashKinematics {
        throw_vel,
        angvel: bike_angvel + spin,
        pivot: rider_pivot,
    }
}

/// The downed bike's slide after a knock: its own ground velocity plus a share of the
/// rider's push, as (speed, slip about `yaw`), and the side it tips to (+1 left).
fn knock_bike_shove(yaw: f32, bike_linvel: Vec3, knock: &RideKnock) -> (f32, f32, f32) {
    let forward = Quat::from_rotation_z(yaw) * Vec3::X;
    let impulse = knock_impulse(knock, forward).with_z(0.0) * KNOCK_BIKE_SHARE;
    let v = bike_linvel.with_z(0.0) + impulse;
    let speed = v.length();
    let slip = if speed > 1e-3 { wrap_angle(v.y.atan2(v.x) - yaw) } else { 0.0 };
    let left = Vec3::Z.cross(forward);
    let side = if impulse.dot(left) >= 0.0 { 1.0 } else { -1.0 };
    (speed, slip, side)
}

/// The console's simulated hit: a melee blow from an attacker at `(dx, dy)` (game
/// units from the rider), its damage `force`; or an explosion centred there with EXPL
/// force `force`, which the console always lets past the vanilla knockdown roll.
fn console_knock(blast: bool, dx: f32, dy: f32, force: f32) -> RideKnock {
    RideKnock {
        kind: if blast { KnockKind::Explosion } else { KnockKind::Melee },
        dir: [-dx, -dy, 0.0],
        force,
        heavy: false,
        knockdown: blast,
        power_attack: false,
        blast: None,
    }
}

#[derive(Clone, Copy, Debug)]
struct CrashKinematics {
    throw_vel: Vec3,
    angvel: Vec3,
    pivot: Vec3,
}

fn flip_crash_throw(
    bike_pos: Vec3,
    rider_pivot: Vec3,
    bike_linvel: Vec3,
    bike_angvel: Vec3,
    forward: Vec3,
    kind: FlipKind,
) -> CrashKinematics {
    let fwd = forward.with_z(0.0).try_normalize().unwrap_or(Vec3::X);
    let left = Vec3::Z.cross(fwd);
    let right = -left;
    let (impulse, extra_spin) = match kind {
        FlipKind::Wheelie => (
            -fwd * FLIP_LOOP_BACK + Vec3::Z * FLIP_LOOP_UP,
            right * FLIP_LOOP_SPIN,
        ),
        FlipKind::Stoppie => (
            fwd * FLIP_ENDO_FWD + Vec3::Z * FLIP_ENDO_UP,
            left * FLIP_ENDO_SPIN,
        ),
    };
    let mut throw_vel = bike_linvel + bike_angvel.cross(rider_pivot - bike_pos) + impulse;
    if throw_vel.length() > CRASH_MAX_SPEED {
        throw_vel = throw_vel.clamp_length_max(CRASH_MAX_SPEED);
    }
    CrashKinematics {
        throw_vel,
        angvel: bike_angvel + extra_spin,
        pivot: rider_pivot,
    }
}

fn crash_throw(
    bike_pos: Vec3,
    rider_pivot: Vec3,
    bike_linvel: Vec3,
    bike_angvel: Vec3,
    forward: Vec3,
    lost: f32,
) -> CrashKinematics {
    let scale = ((lost - CRASH_IMPACT_SPEED) / CRASH_SCALE_SPAN).clamp(0.0, 1.0);
    let pitch_up = CRASH_PITCH_UP_MIN + (CRASH_PITCH_UP_MAX - CRASH_PITCH_UP_MIN) * scale;
    let pitch_spin = CRASH_PITCH_SPIN_MIN + (CRASH_PITCH_SPIN_MAX - CRASH_PITCH_SPIN_MIN) * scale;
    let travel = bike_linvel
        .with_z(0.0)
        .try_normalize()
        .or_else(|| forward.with_z(0.0).try_normalize())
        .unwrap_or(Vec3::X);
    // Right-hand rotation about left-of-travel pitches the head forward over the bars.
    let left = Vec3::Z.cross(travel);
    let pitch_angvel = left * pitch_spin;
    // Conserve pre-impact momentum at every bone:
    //   v(p) = bike_linvel + bike_angvel × (p - bike_pos) + Z * pitch_up + pitch_angvel × (p - rider_pivot)
    //        = v_pivot + (bike_angvel + pitch_angvel) × (p - rider_pivot).
    let mut throw_vel =
        bike_linvel + bike_angvel.cross(rider_pivot - bike_pos) + Vec3::Z * pitch_up;
    if throw_vel.length() > CRASH_MAX_SPEED {
        throw_vel = throw_vel.clamp_length_max(CRASH_MAX_SPEED);
    }
    CrashKinematics {
        throw_vel,
        angvel: bike_angvel + pitch_angvel,
        pivot: rider_pivot,
    }
}

impl DownedBike {
    fn lean_at(&self, tip_elapsed: f32) -> f32 {
        let t = (tip_elapsed / TIP_TIME).clamp(0.0, 1.0);
        self.start_lean + (self.target_lean - self.start_lean) * (t * t)
    }

    fn lean(&self) -> f32 {
        self.lean_at(self.tip_elapsed)
    }

    fn step_tip_and_spin(&mut self, dt: f32) -> f32 {
        self.tip_elapsed = (self.tip_elapsed + dt).min(TIP_TIME);
        let decel = SLIDE_DECEL * dt;
        if self.speed.abs() <= decel {
            self.speed = 0.0;
        } else {
            self.speed -= self.speed.signum() * decel;
        }
        let w_decel = WHEEL_SPIN_DECEL * dt;
        if self.wheel_speed.abs() <= w_decel {
            self.wheel_speed = 0.0;
        } else {
            self.wheel_speed -= self.wheel_speed.signum() * w_decel;
        }
        self.spin = wheel_angle(self.spin, self.wheel_speed * dt);
        self.lean()
    }

    /// Adds `dv` (game space, horizontal part only) to the slide, kept as speed and slip.
    fn push_ground(&mut self, dv: Vec3) {
        let v = bike_horizontal_velocity(self.yaw, self.slip, self.speed, None) + dv.with_z(0.0);
        self.speed = v.length();
        self.slip = if self.speed > 1e-3 { wrap_angle(v.y.atan2(v.x) - self.yaw) } else { 0.0 };
    }

    /// Pivots the bike off an edge its `side` end (+1 front) hangs over: that end dips and
    /// the bike slides toward it.
    fn tip_off_edge(&mut self, side: f32, gravity: f32, dt: f32) {
        let forward = Quat::from_rotation_z(self.yaw) * Vec3::X;
        self.push_ground(forward * side * OVERHANG_SLIDE_G * gravity.max(0.0) * dt);
        let s = &mut self.suspension;
        let grade = s.grade - side * OVERHANG_TIP_RATE * dt;
        s.grade = grade.clamp(-OVERHANG_TIP_MAX, OVERHANG_TIP_MAX);
    }

    fn settled(&self) -> bool {
        self.tip_elapsed >= TIP_TIME
            && self.speed == 0.0
            && self.wheel_speed == 0.0
            && !self.suspension.airborne()
    }
}

fn rebound(velocity: Vec3, normal: [f32; 3]) -> Vec3 {
    let n = Vec3::from_array(normal)
        .with_z(0.0)
        .try_normalize()
        .unwrap_or_else(|| -velocity.normalize_or_zero());
    let incoming = n * velocity.dot(n).min(0.0);
    (velocity - incoming) * SLIDE_RETENTION - incoming * RESTITUTION
}

/// Test helper: [`constrain_with_pillion`] with no pillion rider.
/// `from` is the previous tick's `(position, yaw)`.
#[cfg(test)]
fn constrain(
    phys: &mut PhysState,
    from: (Vec3, f32),
    pos: &mut Vec3,
    yaw: &mut f32,
    speed: &mut f32,
    bike: Option<u32>,
    slip: &mut f32,
) -> Sweep {
    constrain_with_pillion(phys, from, pos, yaw, speed, ([bike, None], 0, STEP_HEIGHT, 0.0), slip)
}

/// Sweep the bike from `from` (the previous tick's `(position, yaw)`) to `pos`/`yaw`.
/// `exclude` is `[bike chassis, pillion occupant]`, both ignored by the sweep, then its driver, the
/// height its box starts above the wheels and the grade it is climbing (radians). A mod's rig that
/// ignores the driver or the pillion lets the bike through, and one the bike is in lets it out.
fn constrain_with_pillion(
    phys: &mut PhysState,
    (start, old): (Vec3, f32),
    pos: &mut Vec3,
    yaw: &mut f32,
    speed: &mut f32,
    ([bike, pillion], driver, clearance, grade): ([Option<u32>; 2], u32, f32, f32),
    slip: &mut f32,
) -> Sweep {
    // Leave the step clearance out of the sweep only. The parked box reaches the floor.
    let [length, width, half_height] = HALF;
    let height = half_height - clearance * 0.5;
    let shape = fnv_collide::Shape::Box {
        half_extents: [length, width, height],
    };
    // Going up, forwards or backing, the box lies along the road. Held level its leading end
    // runs under a steep road and meets the end faces buried where a mod's road blocks join.
    // Never on the way down: a box tipped at the ground would catch the flat at the foot.
    let up = grade * speed.signum() > 0.0;
    let tilt = if up { grade.clamp(-MAX_GRADE_ANGLE, MAX_GRADE_ANGLE) } else { 0.0 };
    let climb = Quat::from_rotation_y(-tilt);
    let pose = |at: Vec3, angle| {
        let turn = Quat::from_rotation_z(angle) * climb;
        fnv_collide::Iso {
            translation: (at + turn * Vec3::Z * (clearance + height)).to_array(),
            rotation: Mat3::from_quat(turn).transpose().to_cols_array(),
        }
    };
    // Uphill terrain overlap can return a horizontal wall normal.
    let mut filter = fnv_phys::Filter {
        no_terrain: true,
        ..default()
    };
    filter.exclude.extend(bike.map(fnv_phys::Key::Ref));
    if let Some(occ) = pillion {
        filter.exclude.push(fnv_phys::Key::Character(occ));
        filter.exclude.push(fnv_phys::Key::Actor(occ));
    }
    let (ignore, passes) = if let Some(c) = &phys.player {
        filter.exclude.push(c.key());
        filter.exclude.extend(c.carrier);
        (bike_ignores(c.ignore_layers), c.passes_characters)
    } else {
        (bike_ignores(fnv_phys::layers::character_ignores()), false)
    };
    // The own player has physics ID zero, as in the rigs' ignore lists.
    let ids = [driver, pillion.unwrap_or(driver)].map(|id| if id == FormId::PLAYER_REF.0 { 0 } else { id });
    let queries = phys.world.queries_no_hitvol().for_character(ignore, passes);
    let turn = *yaw - old;
    let steps = turn.abs().to_degrees().ceil() as usize;
    // [design] The bike takes 50 degrees. PLAYER_MAX_SLOPE_DEG is 47 on foot.
    let walkable = MAX_GRADE_ANGLE.cos();
    let distance = (*pos - start).length();
    // Loose things are no walls: they are found first, left out of what follows and knocked away.
    let heading = Quat::from_rotation_z(*slip) * (Quat::from_rotation_z(*yaw) * Vec3::X) * speed.signum();
    let mut loose = Vec::new();
    let leaving = if distance > 0.0 {
        queries.rigs_to_leave(&shape, &pose(start, old), heading.to_array(), &ids).unwrap_or_default()
    } else {
        Vec::new()
    };
    let rigs = RigFilter { actors: &ids, leaving: &leaving };
    while distance > 0.0 && loose.len() < LOOSE_HITS {
        let ahead = heading * (distance + 1.0);
        let Ok(Some(hit)) = sweep_ride_walls(&queries, &shape, &pose(start, *yaw), ahead, (&filter, rigs), walkable) else {
            break;
        };
        let Some(fnv_phys::Owner::Ref { form_id, .. }) = hit.owner else {
            break;
        };
        let Some(mass) = queries.loose_mass(form_id) else {
            break;
        };
        filter.exclude.push(fnv_phys::Key::Ref(form_id));
        loose.push((form_id, mass, hit));
    }
    let mut center = start;
    let step = turn / steps.max(1) as f32;
    let before = pose(start, old);
    // Compare actual poses at most a degree apart against the original depth.
    for i in 1..=steps {
        let angle = old + step * i as f32;
        let deeper = |at| {
            let after = pose(at, angle);
            let wall = queries.deeper_wall(&shape, &before, &after, &filter, walkable)?;
            let rig = queries.deeper_rig_wall(&shape, &before, &after, rigs, walkable)?;
            Ok::<_, fnv_phys::ConvertError>(match (wall, rig) {
                (Some(wall), Some(rig)) => Some(if rig.1 > wall.1 { rig } else { wall }),
                (wall, rig) => wall.or(rig),
            })
        };
        let check = deeper(center);
        if let Ok(None) = check {
            continue;
        }
        // Even a tiny turn swings a square front corner into a head-on wall.
        // Ease back by the extra depth only if the rear and sides stay clear.
        if let Ok(Some((normal, depth))) = check {
            let outward = Vec3::from_array(normal).with_z(0.0);
            let forward = Quat::from_rotation_z(old) * Vec3::X;
            let shift = outward * ((depth + 0.02) / outward.length_squared().max(0.01));
            if outward.dot(forward) < -0.7
                && shift.length() <= width * step.abs() + 0.1
                && matches!(
                    sweep_ride_walls(
                        &queries,
                        &shape,
                        &pose(center, angle - step),
                        shift,
                        (&filter, rigs),
                        walkable
                    ),
                    Ok(None)
                )
                && matches!(deeper(center + shift), Ok(None))
            {
                center += shift;
                continue;
            }
        }
        *yaw = old;
        center = start;
        break;
    }
    *pos = center;
    if distance == 0.0 {
        return Sweep::Idle;
    }
    let start = center;
    let forward = Quat::from_rotation_z(*yaw) * Vec3::X;
    let dir = Quat::from_rotation_z(*slip) * forward * speed.signum();
    let motion = dir * distance;
    *pos = start + motion;
    // The road can lift a climbing bike into what hangs over it, a trailer across the road. The
    // box is then in it and backing out counts as driving into it too: backing, let that go.
    if *speed < 0.0 {
        for _ in 0..2 {
            let held = sweep_ride_walls(&queries, &shape, &pose(start, *yaw), motion, (&filter, rigs), walkable);
            let Ok(Some(hit)) = held else { break };
            let Some(fnv_phys::Owner::Ref { form_id, .. }) = hit.owner else { break };
            if distance * hit.fraction > 1.0 || hit.normal[2] > -walkable {
                break;
            }
            filter.exclude.push(fnv_phys::Key::Ref(form_id));
        }
    }
    // Ignore separating contacts on both casts, including when backing out.
    let cast = |at, delta: Vec3| {
        sweep_ride_walls(&queries, &shape, &pose(at, *yaw), delta, (&filter, rigs), walkable)
    };
    let closing = speed.abs();
    let swept = match cast(start, motion) {
        Ok(Some(hit)) => {
            let travel = distance * hit.fraction;
            let advance = (travel - 1.0).max(0.0);
            *pos = start + dir * advance;
            let initial = speed.abs();
            let incoming_vel = dir * initial;
            // The contact that took the most: it says whether the rider is thrown.
            let mut worst = hit;
            let mut loss = normal_loss(incoming_vel, hit.normal);
            let mut outgoing = rebound(incoming_vel, hit.normal);
            let tangent = Vec3::Z
                .cross(Vec3::from_array(hit.normal))
                .normalize_or_zero();
            let slide = tangent * (dir.dot(tangent) * SLIDE_RETENTION * (distance - advance));
            if slide.length_squared() > 0.0 {
                match cast(*pos, slide) {
                    Ok(None) => *pos += slide,
                    Ok(Some(block)) => {
                        let free = (slide.length() * block.fraction - 1.0).max(0.0);
                        *pos += slide.normalize() * free;
                        let second = normal_loss(outgoing, block.normal);
                        if second > loss {
                            (loss, worst) = (second, block);
                        }
                        outgoing = rebound(outgoing, block.normal);
                    }
                    Err(_) => {
                        *speed = 0.0;
                        return Sweep::Error;
                    }
                }
            }
            // Bound total loss even if the slide hits a second wall in a corner.
            let sign = outgoing.dot(forward).signum();
            *speed = sign * outgoing.length().clamp(initial * RESTITUTION, initial);
            let axis = outgoing * sign;
            *slip = forward.cross(axis).z.atan2(forward.dot(axis));
            Sweep::Hit(travel, loss, worst)
        }
        Ok(None) => Sweep::Clear(distance),
        Err(_) => {
            *pos = start;
            *yaw = old;
            *speed = 0.0;
            Sweep::Error
        }
    };
    let (mut lost, mut heaviest) = (0.0, None::<(f32, WallHit)>);
    for (form_id, mass, hit) in loose {
        // No mass, or none that makes sense: light.
        let mass = if mass.is_finite() { mass.max(0.0) } else { 0.0 };
        let theirs = phys.world.ref_velocity(form_id).map_or(Vec3::ZERO, Vec3::from_array);
        // Each is met at the speed the ones before it left, so several never add up to a wall.
        let (loss, gain) = loose_hit(closing - lost - theirs.dot(heading), mass);
        let push = (heading + Vec3::Z * LOOSE_LIFT).normalize_or_zero() * (gain * mass);
        phys.world.push_ref(form_id, hit.point, push.to_array(), LOOSE_MOST_SPEED);
        lost += loss;
        if heaviest.as_ref().is_none_or(|(most, _)| mass > *most) {
            heaviest = Some((mass, hit));
        }
    }
    if lost > 0.0 {
        *speed = speed.signum() * (speed.abs() - lost).max(0.0);
    }
    match (swept, heaviest) {
        (Sweep::Clear(travel), Some((mass, hit))) if mass >= LOOSE_FELT => Sweep::Loose(travel, lost, mass, hit),
        (swept, _) => swept,
    }
}

fn axle_road(
    phys: &mut PhysState,
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    half_wb_u: f32,
    bike: Option<u32>,
) -> Road {
    probe_axles(phys, pos, yaw, pitch, half_wb_u, bike, 140.0)
}

type AxleSamples = (Road, Vec3, [Option<fnv_phys::RayHit>; 2]);

fn axle_road_with_normal(
    phys: &mut PhysState,
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    half_wb_u: f32,
    bike: Option<u32>,
) -> AxleSamples {
    probe_axles_with_normal(phys, pos, yaw, pitch, half_wb_u, bike, 140.0)
}

/// The axle roads (as [`probe_axles`]) and the mean ground normal under them (`Z` when
/// neither hit has one facing up), plus the front and rear ray hits.
fn probe_axles_with_normal(
    phys: &mut PhysState,
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    half_wb_u: f32,
    bike: Option<u32>,
    depth: f32,
) -> AxleSamples {
    let filter = road_filter(phys, bike);
    let queries = phys.world.queries_no_hitvol();
    let ground = |at: Vec3| {
        let down = |above: f32| {
            queries.ray(
                (at + Vec3::Z * above).to_array(),
                Vec3::NEG_Z.to_array(),
                above + depth,
                &filter,
            )
        };
        down(60.0)
            .or_else(|| down(140.0).filter(|h| matches!(h.owner, fnv_phys::Owner::Terrain { .. })))
            .and_then(|h| {
                let z = h.point[2];
                z.is_finite().then(|| (z, Vec3::from_array(h.normal), h))
            })
    };
    let axle = Quat::from_rotation_z(yaw) * Vec3::X * half_wb_u * pitch.cos();
    let f = ground(pos + axle);
    let r = ground(pos - axle);
    let road = [f.map(|x| x.0), r.map(|x| x.0)];
    let mut sum = Vec3::ZERO;
    for sample in [f, r].into_iter().flatten() {
        if sample.1.is_finite() && sample.1.z > 0.1 {
            sum += sample.1;
        }
    }
    let normal = sum.try_normalize().unwrap_or(Vec3::Z);
    (road, normal, [f.map(|s| s.2), r.map(|s| s.2)])
}

fn probe_axles(
    phys: &mut PhysState,
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    half_wb_u: f32,
    bike: Option<u32>,
    depth: f32,
) -> Road {
    let filter = road_filter(phys, bike);
    let queries = phys.world.queries_no_hitvol();
    let ground = |at: Vec3| {
        let down = |above: f32| {
            queries.ray(
                (at + Vec3::Z * above).to_array(),
                Vec3::NEG_Z.to_array(),
                above + depth,
                &filter,
            )
        };
        // A steep face can rise above the usual probe in one full-speed tick.
        down(60.0)
            .or_else(|| down(140.0).filter(|h| matches!(h.owner, fnv_phys::Owner::Terrain { .. })))
            .map(|h| h.point[2])
            .filter(|z| z.is_finite())
    };
    let axle = Quat::from_rotation_z(yaw) * Vec3::X * half_wb_u * pitch.cos();
    [ground(pos + axle), ground(pos - axle)]
}

/// The ground height under `at` (game units), probed as [`probe_axles`] probes an axle.
fn probe_ground(phys: &mut PhysState, at: Vec3, bike: Option<u32>, depth: f32) -> Option<f32> {
    let filter = road_filter(phys, bike);
    let queries = phys.world.queries_no_hitvol();
    let down = |above: f32| {
        queries.ray(
            (at + Vec3::Z * above).to_array(),
            Vec3::NEG_Z.to_array(),
            above + depth,
            &filter,
        )
    };
    down(60.0)
        .or_else(|| down(140.0).filter(|h| matches!(h.owner, fnv_phys::Owner::Terrain { .. })))
        .map(|h| h.point[2])
        .filter(|z| z.is_finite())
}

// [design 12-18] Ground this far below an axle, or below the bike's middle, no longer holds
// a riderless bike up there: the one step a wheel can drop without leaving the road.
const OVERHANG_DROP: f32 = STEP_HEIGHT;
// [design 12-18] A riderless bike whose mass hangs past an edge pivots off it (owner: a
// bike hung off a rock face "like a kite"): the hanging end dips at this rate (rad/s), at
// most this far, and the bike slides off toward that end at this share of gravity, since
// friction does not hold a body tipping over an edge.
const OVERHANG_TIP_RATE: f32 = 90_f32.to_radians();
const OVERHANG_TIP_MAX: f32 = 60_f32.to_radians();
const OVERHANG_SLIDE_G: f32 = 0.5;
// [design 12-18] A bike lying on ground steeper than this slides down it, as by Coulomb
// friction with mu = tan(35 deg) ~ 0.7 (metal and plastic on dirt and rock); on gentler
// ground it lies where it stops.
const DOWNED_SLIDE_SLOPE: f32 = 35_f32.to_radians();
// [design 12-18] A bike on its side stand stays up on ground up to this steep; steeper, it
// falls over and lies (or slides) as a knocked-over bike does.
const STAND_MAX_SLOPE: f32 = 30_f32.to_radians();

/// Which end of a riderless bike tips over an edge: `1.0` the front, `-1.0` the rear, `0.0`
/// neither. It tips when its middle (where its mass is) has no ground under it and only one
/// axle does: the edge then lies between that axle and the middle.
fn overhang_side(road: Road, middle: Option<f32>, z: f32, pitch: f32, half_wb_u: f32) -> f32 {
    let held = |ground: Option<f32>, at: f32| ground.is_some_and(|h| at - h <= OVERHANG_DROP);
    if held(middle, z) {
        return 0.0;
    }
    let rise = half_wb_u * pitch.sin();
    match (held(road[0], z + rise), held(road[1], z - rise)) {
        (true, false) => -1.0,
        (false, true) => 1.0,
        _ => 0.0,
    }
}

/// Horizontal downhill acceleration (u/s²) of a bike lying on ground with `normal`: gravity
/// along the slope less friction, zero on ground no steeper than [`DOWNED_SLIDE_SLOPE`].
fn slope_slide_accel(normal: Vec3, gravity: f32) -> Vec3 {
    let Some(n) = normal.try_normalize() else {
        return Vec3::ZERO;
    };
    if n.z <= 0.0 {
        return Vec3::ZERO;
    }
    let slope = n.z.min(1.0).acos();
    if slope <= DOWNED_SLIDE_SLOPE {
        return Vec3::ZERO;
    }
    let along = gravity.max(0.0) * (slope.sin() - DOWNED_SLIDE_SLOPE.tan() * slope.cos());
    n.with_z(0.0).normalize_or_zero() * along * slope.cos()
}

/// Whether the side stand holds a parked bike up on ground with `normal`.
fn stand_holds(normal: Vec3) -> bool {
    normal.try_normalize().is_none_or(|n| n.z >= STAND_MAX_SLOPE.cos())
}

/// The side (+1 left) a bike at `yaw` falls toward when pushed along `toward`; `fallback`
/// when the push has no sideways part.
fn fall_side(yaw: f32, toward: Vec3, fallback: f32) -> f32 {
    let left = Vec3::Z.cross(Quat::from_rotation_z(yaw) * Vec3::X);
    let d = toward.with_z(0.0).dot(left);
    if d.abs() < 1e-4 {
        fallback
    } else {
        d.signum()
    }
}

fn passable(
    start: Vec3,
    pos: &mut Vec3,
    yaw: f32,
    pitch: f32,
    half_wb_u: f32,
    [front, rear]: Road,
) -> bool {
    let axle = Quat::from_rotation_z(yaw) * Vec3::X;
    let rise = half_wb_u * pitch.sin();
    let delta = *pos - start;
    let distance = delta.truncate().length();
    let leading = if delta.dot(axle) < 0.0 {
        rear.map(|h| h + rise)
    } else {
        front.map(|h| h - rise)
    };
    if distance > 0.0
        && leading.is_some_and(|z| z - start.z > STEP_HEIGHT + distance * MAX_GRADE_ANGLE.tan())
    {
        *pos = start;
        return false;
    }
    true
}

// Kinematic tyre scrub. Suppress parking-speed pivot noise and count
// longitudinal motion against a locked rear tyre as sliding.
fn wheel_slip(speed: f32, lateral: f32, locked: bool) -> f32 {
    let sliding = if locked { speed.hypot(lateral) } else { lateral.abs() };
    (sliding / speed.abs().max(UNITS_PER_M)).min(1.0)
}

/// How fast a wheel `axle` game units ahead of the middle goes sideways, turned by `steer` on a
/// bike that slides by `slip` and turns at `turn` radians a second.
fn wheel_lateral(speed: f32, slip: f32, turn: f32, axle: f32, steer: f32) -> f32 {
    speed * (slip - steer).sin() + turn * axle * steer.cos()
}

// A wheel's rolling radius, game units.
const WHEEL_ROLL: f32 = 23.2;

/// Where a wheel is drawn: `rest` as the model has it, turned to `spin` and `rise` game units up.
pub fn wheel_pose(rest: Transform, spin: f32, rise: f32, scale: f32) -> Transform {
    Transform {
        translation: rest.translation + Vec3::Y * rise / scale.max(f32::EPSILON),
        rotation: rest.rotation * Quat::from_rotation_z(spin),
        ..rest
    }
}

// +X travel, +Y up. The bottom of the tyre moves toward -X.
fn wheel_angle(angle: f32, travel: f32) -> f32 {
    (angle - travel / WHEEL_ROLL) % std::f32::consts::TAU
}

// [design] Game units, radians and seconds. The resting bank never steers.
const STOP_SPEED: f32 = 30.0;
const FOOT_OUT: f32 = 0.35 * 70.0;
const REST_BANK: f32 = 6_f32.to_radians();
const FOOT_TIME: f32 = 0.30;

#[derive(Default)]
struct Stop {
    amount: f32,
    ground: Option<Vec3>,
}

impl Stop {
    fn step(&mut self, hit: Option<Vec3>, dt: f32) {
        if hit.is_some() {
            static ON: std::sync::Once = std::sync::Once::new();
            ON.call_once(|| info!("mod ride: stop pose on"));
        }
        self.ground = hit.or(self.ground);
        let direction = if hit.is_some() { 1.0 } else { -1.0 };
        self.amount = (self.amount + direction * dt / FOOT_TIME).clamp(0.0, 1.0);
        if self.amount == 0.0 {
            self.ground = None;
        }
    }

    fn blend(&self) -> f32 {
        self.amount * self.amount * (3.0 - 2.0 * self.amount)
    }
}

/// Whether a bike at `speed` that did `before` a step ago is stopping, so its rider puts a foot
/// down.
fn comes_to_rest(speed: f32, before: f32) -> bool {
    speed.abs() < STOP_SPEED && (speed == 0.0 || speed.abs() < before.abs())
}

/// The ground a rider's left foot reaches beside a bike at `pos`; `left` is level.
fn foot_ground(phys: &mut PhysState, pos: Vec3, peg: Option<Vec3>, left: Vec3, bike: Option<u32>) -> Option<Vec3> {
    let origin = peg.unwrap_or(pos + left * 12.6) + left * FOOT_OUT + Vec3::Z * STEP_HEIGHT;
    let filter = road_filter(phys, bike);
    phys.world
        .queries_no_hitvol()
        .ray(origin.to_array(), Vec3::NEG_Z.to_array(), STEP_HEIGHT + 60.0, &filter)
        .map(|h| Vec3::from_array(h.point))
        .filter(|pt| pt.is_finite() && (pt.z - pos.z).abs() <= STEP_HEIGHT)
}

/// The left foot of a co-op guest at the bars of a bike the host moves, a step ago.
#[derive(Default)]
struct GuestFoot {
    stop: Stop,
    speed: f32,
    at: Vec3,
}

impl GuestFoot {
    fn rest(&mut self, phys: Option<&mut PhysState>, bike: Option<u32>, mut pose: RidePose, speed: f32, dt: f32) -> RidePose {
        // The speed comes smoothed from the host's packets: near nothing is a stop.
        let speed = if speed.abs() < 1.0 { 0.0 } else { speed };
        let left = (pose.bike_frame * Vec3::NEG_X).with_z(0.0).normalize_or_zero();
        let hit = phys
            .filter(|_| comes_to_rest(speed, self.speed))
            .and_then(|phys| foot_ground(phys, pose.bike_origin, pose.pegs[0], left, bike));
        // A foot coming up goes along with the bike.
        if let (None, Some(ground)) = (hit, &mut self.stop.ground) {
            *ground += pose.bike_origin - self.at;
        }
        self.stop.step(hit, dt);
        self.speed = speed;
        self.at = pose.bike_origin;
        pose.left_ground = self.stop.ground.map(|ground| (ground, self.stop.blend()));
        pose
    }
}

// [owner-feel] Rider pose channels settle to ~95% of a step in this time, with no overshoot.
const POSE_EASE_TIME: f32 = 0.3;
/// A mod's rider goes into a turn in half that: half way there before the bike is.
const RIDER_LEAD_TIME: f32 = 0.15;

/// Critically damped follower (implicit integration, stable for any dt).
#[derive(Clone, Copy, Debug, Default)]
struct Ease {
    x: f32,
    v: f32,
}

impl Ease {
    fn step(&mut self, target: f32, settle: f32, dt: f32) -> f32 {
        let dt = dt.clamp(0.0, MAX_DT);
        if dt <= 0.0 {
            return self.x;
        }
        // 1 - (1 + wt) e^-wt reaches 0.95 at wt ~= 4.74.
        let omega = 4.74 / settle.max(1e-3);
        let f = 1.0 + 2.0 * dt * omega;
        let oo = omega * omega;
        let hoo = dt * oo;
        let hhoo = dt * hoo;
        let inv = 1.0 / (f + hhoo);
        let x = (f * self.x + dt * self.v + hhoo * target) * inv;
        let v = (self.v + hoo * (target - self.x)) * inv;
        self.x = x;
        self.v = v;
        x
    }
}

/// Eased rider animation inputs, so mount, lean/hang-off, weight shift, throttle and brake
/// poses blend in and out instead of snapping with digital keys.
#[derive(Clone, Copy, Debug, Default)]
struct PoseEase {
    throttle: Ease,
    brake: Ease,
    weight_shift: Ease,
    hang_off: Ease,
}

impl PoseEase {
    fn step(&mut self, throttle: f32, brake: f32, weight_shift: f32, hang_off: f32, turn_time: f32, dt: f32) {
        self.throttle.step(throttle, POSE_EASE_TIME, dt);
        self.brake.step(brake, POSE_EASE_TIME, dt);
        self.weight_shift.step(weight_shift, POSE_EASE_TIME, dt);
        self.hang_off.step(hang_off, turn_time, dt);
    }
}

fn bike_rotation(yaw: f32, pitch: f32, lean: f32) -> Quat {
    // Local +X joins the tyre contacts. Positive yaw turns toward Bevy -Z.
    Quat::from_rotation_y(yaw) * Quat::from_rotation_z(pitch) * Quat::from_rotation_x(-lean)
}

/// The yaw, pitch and lean [`bike_rotation`] turns into `rotation`, the lean the short way round:
/// a rotation and its negated quaternion are the same turn, and either may come here.
fn bike_angles(rotation: Quat) -> (f32, f32, f32) {
    let forward = rotation * Vec3::X;
    let (yaw, pitch) = ((-forward.z).atan2(forward.x), forward.y.clamp(-1.0, 1.0).asin());
    let roll = bike_rotation(yaw, pitch, 0.0).inverse() * rotation;
    let lean = -(if roll.w < 0.0 { -roll } else { roll }).to_scaled_axis().x;
    (yaw, pitch, lean)
}

impl RidePose {
    /// What a rider whose bike another game moves does at the bars, read from the bike as it is
    /// drawn (`rotation`, Bevy space): the lean, the pitch, the body's shift into the turn and the
    /// controls held. `speed` in game units a second.
    pub fn at_the_bars(self, rotation: Quat, speed: f32, (gas, brake): (f32, f32), seconds: f32) -> Self {
        let (_, pitch, roll) = rotation.to_euler(EulerRot::YZX);
        let rolling = (speed.abs() / STOP_SPEED).min(1.0);
        Self {
            lean: -roll,
            pitch,
            hang_off: (roll / BANK_LIMIT).clamp(-1.0, 1.0) * rolling,
            throttle: gas,
            brake,
            seconds,
            speed_fraction: (speed.abs() / DEFAULT_TOP_SPEED).min(1.0),
            ..self
        }
    }
}

// [design] Cosmetic roll about the contact line, fading over walking speed.
const IDLE_ROLL: f32 = 0.045_f32.to_radians();
const IDLE_HZ: f32 = 11.0;

fn vibration(seconds: f32, speed: f32) -> f32 {
    let fade = (1.0 - speed.abs() / STOP_SPEED).max(0.0);
    IDLE_ROLL * fade * (seconds * IDLE_HZ * std::f32::consts::TAU).sin()
}

/// Convert the rendered bike's Bevy rotation to game-space right, forward and up.
pub fn bike_frame_from_rotation(rotation: Quat) -> Quat {
    Quat::from_mat3(&Mat3::from_cols(
        Vec3::from_array(space::to_game(rotation * Vec3::Z)),
        Vec3::from_array(space::to_game(rotation * Vec3::X)),
        Vec3::from_array(space::to_game(rotation * Vec3::Y)),
    ))
}

/// The bike root rotation that [`bike_frame_from_rotation`] reads as `frame`: all of it, so a
/// bike drawn from a frame another game sent leans and tips as it does there.
pub fn bike_rotation_from_frame(frame: Quat) -> Quat {
    let axes = Quat::from_mat3(&Mat3::from_cols(Vec3::Z, Vec3::X, Vec3::Y));
    (Quat::from_rotation_x(-FRAC_PI_2) * frame * axes.inverse()).normalize()
}

fn crash_push_dir(throw_vel: Vec3, forward: Vec3) -> Vec3 {
    let horiz = throw_vel
        .with_z(0.0)
        .try_normalize()
        .or_else(|| forward.with_z(0.0).try_normalize())
        .unwrap_or(Vec3::X);
    // Bias upward as well as forward along the throw so overlapping limbs lift
    // cleanly clear of the seat/tank without pushing into a front impact wall.
    (horiz * 0.5 + Vec3::Z).normalize()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TipOutcome {
    Clear,
    BlockedRagdoll,
    BlockedWall,
}

fn bike_iso(pos: Vec3, yaw: f32, pitch: f32, lean: f32) -> fnv_collide::Iso {
    let rot = bike_rotation(yaw, pitch, lean);
    let basis = |axis| Vec3::from_array(space::to_game(rot * axis));
    let m = Mat3::from_cols(basis(Vec3::X), basis(Vec3::NEG_Z), basis(Vec3::Y));
    fnv_collide::Iso {
        translation: pos.to_array(),
        rotation: m.transpose().to_cols_array(),
    }
}

fn downed_boxes(pos: Vec3, yaw: f32, pitch: f32, lean: f32) -> [(fnv_collide::Iso, [f32; 3]); 3] {
    let root = bike_iso(pos, yaw, pitch, lean);
    CHASSIS_BOXES.map(|(center, half)| {
        let local = fnv_collide::Iso {
            translation: center,
            rotation: fnv_collide::Iso::IDENTITY.rotation,
        };
        (root.compose(&local), half)
    })
}

fn downed_world_filter(phys: &PhysState, bike: Option<u32>) -> fnv_phys::Filter {
    let mut filter = fnv_phys::Filter {
        no_terrain: true,
        no_actors: true,
        exclude_layers: bike_ignores(fnv_phys::layers::object_ignores()),
        ..default()
    };
    filter.exclude.extend(bike.map(fnv_phys::Key::Ref));
    if let Some(c) = &phys.player {
        filter.exclude.push(c.key());
    }
    filter
}

fn sweep_downed_compound(
    phys: &mut PhysState,
    boxes: &[(fnv_collide::Iso, [f32; 3])],
    motion: Vec3,
    world_filter: &fnv_phys::Filter,
    walkable: f32,
) -> Result<Option<(Option<u32>, WallHit)>, fnv_phys::ConvertError> {
    let world_hit = {
        let queries = phys.world.queries_no_hitvol();
        let mut best: Option<WallHit> = None;
        for (iso, half) in boxes {
            let shape = fnv_collide::Shape::Box { half_extents: *half };
            let rigs = RigFilter::default();
            if let Some(hit) = sweep_ride_walls(&queries, &shape, iso, motion, (world_filter, rigs), walkable)? {
                if best.is_none_or(|b| hit.fraction < b.fraction) {
                    best = Some(hit);
                }
            }
        }
        best
    };
    let rag_hit = phys
        .world
        .sweep_boxes_against_ragdolls(boxes, motion.to_array())
        .map(|(actor, h)| (actor, WallHit { owner: Some(h.owner), fraction: h.fraction, point: h.point, normal: h.normal }));
    Ok(match (world_hit, rag_hit) {
        (Some(w), Some((actor, r))) => {
            if r.fraction <= w.fraction {
                Some((Some(actor), r))
            } else {
                Some((None, w))
            }
        }
        (Some(w), None) => Some((None, w)),
        (None, Some((actor, r))) => Some((Some(actor), r)),
        (None, None) => None,
    })
}

/// Where and how a downed bike lay at the start of a slide step.
#[derive(Clone, Copy)]
struct DownedPose {
    /// Position at the start of the step (game units).
    pos: Vec3,
    /// Heading in radians.
    yaw: f32,
    /// Nose-up pitch in radians.
    pitch: f32,
    /// Side lean in radians.
    lean: f32,
}

fn constrain_downed_slide(
    phys: &mut PhysState,
    DownedPose { pos: start, yaw, pitch, lean }: DownedPose,
    pos: &mut Vec3,
    speed: &mut f32,
    slip: &mut f32,
    bike: Option<u32>,
    dt: f32,
) {
    let distance = speed.abs() * dt;
    if distance <= 0.0 {
        *pos = start;
        return;
    }
    let forward = Quat::from_rotation_z(yaw) * Vec3::X;
    let dir = Quat::from_rotation_z(*slip) * forward * speed.signum();
    let motion = dir * distance;
    let world_filter = downed_world_filter(phys, bike);
    let walkable = MAX_GRADE_ANGLE.cos();
    let start_boxes = downed_boxes(start, yaw, pitch, lean);
    match sweep_downed_compound(phys, &start_boxes, motion, &world_filter, walkable) {
        Ok(Some((rag_actor, hit))) => {
            let travel = distance * hit.fraction;
            let advance = (travel - 1.0).max(0.0);
            *pos = start + dir * advance;
            let initial = speed.abs();
            let incoming_vel = dir * initial;
            let mut outgoing = rebound(incoming_vel, hit.normal);
            let mut hit_ragdoll = rag_actor.is_some();
            if let Some(actor_id) = rag_actor {
                let impact_speed = normal_loss(incoming_vel, hit.normal);
                if impact_speed > DOWNED_RAGDOLL_PUSH_MIN_SPEED {
                    let horiz_away = (-Vec3::from_array(hit.normal))
                        .with_z(0.0)
                        .try_normalize()
                        .unwrap_or(dir);
                    let away = (horiz_away + Vec3::Z * 0.25).normalize_or_zero();
                    let dv = away * (impact_speed * 0.5).min(DOWNED_RAGDOLL_PUSH_CAP);
                    phys.world.push_ragdoll(actor_id, hit.point, dv.to_array());
                }
            }
            let tangent = Vec3::Z
                .cross(Vec3::from_array(hit.normal))
                .normalize_or_zero();
            let slide = tangent * (dir.dot(tangent) * SLIDE_RETENTION * (distance - advance));
            if slide.length_squared() > 0.0 {
                let slide_boxes = downed_boxes(*pos, yaw, pitch, lean);
                match sweep_downed_compound(phys, &slide_boxes, slide, &world_filter, walkable) {
                    Ok(None) => *pos += slide,
                    Ok(Some((rag2, block))) => {
                        let free = (slide.length() * block.fraction - 1.0).max(0.0);
                        *pos += slide.normalize() * free;
                        outgoing = rebound(outgoing, block.normal);
                        hit_ragdoll |= rag2.is_some();
                    }
                    Err(_) => {
                        *speed = 0.0;
                        return;
                    }
                }
            }
            let sign = outgoing.dot(forward).signum();
            let min_speed = if hit_ragdoll {
                0.0
            } else {
                initial * RESTITUTION
            };
            let damp = if hit_ragdoll { 0.5 } else { 1.0 };
            *speed = sign * (outgoing.length() * damp).clamp(min_speed, initial);
            let axis = outgoing * sign;
            *slip = forward.cross(axis).z.atan2(forward.dot(axis));
        }
        Ok(None) => {
            *pos = start + motion;
        }
        Err(_) => {
            *pos = start;
            *speed = 0.0;
        }
    }
}

fn sweep_downed_tip(
    phys: &mut PhysState,
    bike: &mut DownedBike,
    prev_tip_elapsed: f32,
    next_tip_elapsed: f32,
    chassis_id: Option<u32>,
) -> TipOutcome {
    let prev_lean = bike.lean_at(prev_tip_elapsed);
    let target_lean = bike.lean_at(next_tip_elapsed);
    let delta_lean = target_lean - prev_lean;
    if delta_lean.abs() <= 1e-4 {
        return TipOutcome::Clear;
    }
    let steps = (delta_lean.abs().to_degrees() / DOWNED_TIP_STEP_DEG)
        .ceil()
        .max(1.0) as usize;
    let world_filter = downed_world_filter(phys, chassis_id);
    let walkable = MAX_GRADE_ANGLE.cos();
    let mut safe_frac = 0.0_f32;
    let mut prev_boxes = downed_boxes(bike.pos, bike.yaw, bike.suspension.pitch, prev_lean);
    let mut outcome = TipOutcome::Clear;
    for i in 1..=steps {
        let frac = i as f32 / steps as f32;
        let cand_t = prev_tip_elapsed + (next_tip_elapsed - prev_tip_elapsed) * frac;
        let cand_lean = bike.lean_at(cand_t);
        let cand_boxes = downed_boxes(bike.pos, bike.yaw, bike.suspension.pitch, cand_lean);
        if phys
            .world
            .boxes_deeper_into_ragdolls(&prev_boxes, &cand_boxes)
            .is_some()
        {
            outcome = TipOutcome::BlockedRagdoll;
            break;
        }
        let blocked_wall = {
            let queries = phys.world.queries_no_hitvol();
            prev_boxes
                .iter()
                .zip(&cand_boxes)
                .any(|((b_iso, half), (a_iso, _))| {
                    let shape = fnv_collide::Shape::Box {
                        half_extents: *half,
                    };
                    !matches!(
                        queries.deeper_wall(&shape, b_iso, a_iso, &world_filter, walkable),
                        Ok(None)
                    ) || !matches!(
                        queries.deeper_rig_wall(&shape, b_iso, a_iso, RigFilter::default(), walkable),
                        Ok(None)
                    )
                })
        };
        if blocked_wall {
            outcome = TipOutcome::BlockedWall;
            break;
        }
        safe_frac = frac;
        prev_boxes = cand_boxes;
    }
    if outcome != TipOutcome::Clear {
        bike.tip_elapsed = prev_tip_elapsed + (next_tip_elapsed - prev_tip_elapsed) * safe_frac;
    }
    outcome
}

fn log_crash_separation(
    time: Option<Res<Time>>,
    mut ride: ResMut<RideToggle>,
    phys: Option<Res<PhysState>>,
) {
    if ride.crash_monitor.is_none() {
        return;
    }
    let Some(phys) = phys.as_deref() else {
        ride.crash_monitor = None;
        return;
    };
    let dt = time.map_or(0.0, |t| t.delta_secs());
    let mut clear = false;
    if let Some(monitor) = ride.crash_monitor.as_mut() {
        match phys
            .world
            .ragdoll_ref_min_gap(FormId::PLAYER_REF.0, monitor.chassis_id)
        {
            None => {
                if monitor.logged_first {
                    if monitor.window_min.is_finite() {
                        info!(
                            "mod ride: crash separation min_gap={:.3}",
                            monitor.window_min
                        );
                    }
                    clear = true;
                } else {
                    monitor.elapsed += dt;
                    if monitor.elapsed >= CRASH_LOG_WINDOW {
                        clear = true;
                    }
                }
            }
            Some(gap) => {
                if !monitor.logged_first {
                    monitor.logged_first = true;
                    monitor.elapsed = 0.0;
                    monitor.since_log = 0.0;
                    monitor.window_min = f32::INFINITY;
                    info!("mod ride: crash separation min_gap={gap:.3}");
                } else {
                    monitor.elapsed += dt;
                    monitor.since_log += dt;
                    monitor.window_min = monitor.window_min.min(gap);
                    if monitor.since_log >= CRASH_LOG_INTERVAL
                        || monitor.elapsed >= CRASH_LOG_WINDOW
                    {
                        info!(
                            "mod ride: crash separation min_gap={:.3}",
                            monitor.window_min
                        );
                        monitor.since_log = 0.0;
                        monitor.window_min = f32::INFINITY;
                    }
                    if monitor.elapsed >= CRASH_LOG_WINDOW {
                        clear = true;
                    }
                }
            }
        }
    }
    if clear {
        ride.crash_monitor = None;
    }
}

/// The bike's motion just before a crash, taken before the crash resets it.
struct CrashSnapshot {
    /// Heading in radians.
    yaw: f32,
    /// Signed forward speed in game units a second.
    speed: f32,
    /// Linear velocity in game units a second.
    linvel: Vec3,
    /// Angular velocity in radians a second.
    angvel: Vec3,
    /// Side lean in radians when the crash began.
    start_lean: f32,
    /// Speed lost in the crash (game units a second).
    lost: f32,
    /// The part of it the rider is hurt for ([`crash_fall_height`]).
    hurts: f32,
    /// What caused the crash.
    kind: CrashKind,
}

fn crash_mounted(
    ride: &mut RideToggle,
    seat: &mut PlayerSeat,
    player: Option<&mut Player>,
    phys: Option<&mut PhysState>,
    script: Option<&mut ScriptState>,
    fell: Option<&mut Messages<Fell>>,
    CrashSnapshot {
        yaw: pre_yaw,
        speed: pre_speed,
        linvel: pre_linvel,
        angvel: pre_angvel,
        start_lean,
        lost,
        hurts,
        kind: crash_kind,
    }: CrashSnapshot,
) -> Option<(Entity, Quat)> {
    let m = ride.mounted.take()?;
    let forward = Quat::from_rotation_z(pre_yaw) * Vec3::X;
    let kinematics = match crash_kind {
        CrashKind::Impact => {
            crash_throw(m.pos, m.pose.rider, pre_linvel, pre_angvel, forward, lost)
        }
        CrashKind::Flip(kind) => {
            match kind {
                FlipKind::Wheelie => info!("mod ride: flip wheelie"),
                FlipKind::Stoppie => info!("mod ride: flip stoppie"),
            }
            flip_crash_throw(m.pos, m.pose.rider, pre_linvel, pre_angvel, forward, kind)
        }
        CrashKind::Knock(knock) => {
            let d = knock.push_dir().unwrap_or(forward);
            info!(
                "mod ride: knocked off by {} force={:.1} dir=[{:.2},{:.2}]",
                knock.kind.name(),
                knock.force,
                d.x,
                d.y
            );
            knock_throw(m.pos, m.pose.rider, pre_linvel, pre_angvel, forward, &knock)
        }
    };
    info!(
        "mod ride: crash lost={lost:.1} speed={:.0} pitch={:.1} lean={:.1} stick={:.2} throw=[{:.1},{:.1},{:.1}]",
        pre_linvel.length(), m.suspension.pitch.to_degrees(), m.pose.lean.to_degrees(), m.controls.weight_shift,
        kinematics.throw_vel.x, kinematics.throw_vel.y, kinematics.throw_vel.z
    );
    let chassis_id = ride.chassis.get(&m.root).copied();
    if let Some(p) = phys {
        if let Some(c) = p.player.as_mut() {
            c.carrier = None;
        }
        if let Some(id) = chassis_id {
            p.world.clear_ref_passes_ragdoll(id);
        }
    }
    if let Some(player) = player {
        player.body_eye = None;
        if !seat.moved_away && seat.hold.is_some() && seat.on.is_none() {
            player.pitch = m.previous_pitch;
        }
    }
    if seat.on.is_none() {
        seat.game = false;
        seat.hold = None;
        seat.seated = false;
        seat.leave = false;
        seat.look = [0.0; 2];
    }
    let throw = kinematics.throw_vel.to_array();
    let knocked = script
        .and_then(|s| s.rt.as_mut())
        .is_some_and(|rt| rt.game.knock_down(FormId::PLAYER_REF, None, throw));
    if knocked {
        let throw_dir = kinematics
            .throw_vel
            .truncate()
            .try_normalize()
            .or_else(|| forward.truncate().try_normalize())
            .unwrap_or(Vec2::X);
        ride.pending_crash = Some(RideCrash {
            pose: m.pose,
            root: m.root,
            pivot: kinematics.pivot.to_array(),
            angvel: kinematics.angvel.to_array(),
            chassis: chassis_id,
            push_dir: crash_push_dir(kinematics.throw_vel, forward).to_array(),
            throw_dir: throw_dir.to_array(),
        });
        ride.crash_monitor = chassis_id.map(CrashMonitor::new);
    }
    // Whoever sits behind comes off with the driver, as fast. On a guest the host says so.
    let behind = ride.pillion(m.root).filter(|&actor| !ride.coop_guest && actor != FormId::PLAYER_REF.0);
    if let Some(actor) = behind {
        let out = crash_push_dir(kinematics.throw_vel, forward);
        ride.thrown_guests.push(ThrownGuest {
            root: m.root,
            actor,
            velocity: throw,
            spin: kinematics.angvel.to_array(),
            out: [out.x, out.y],
        });
    }
    let height = crash_fall_height(hurts);
    if height > 0.0 {
        if let Some(fell) = fell {
            fell.write(Fell {
                actor: FormId::PLAYER_REF,
                height,
                air_time: 0.0,
                feet: m.pose.rider.to_array(),
            });
        }
    }
    let start_lean = wrap_angle(start_lean);
    let (speed, slip, target_lean) = match crash_kind {
        CrashKind::Knock(knock) => {
            let (speed, slip, side) = knock_bike_shove(m.yaw, pre_linvel, &knock);
            (speed, slip, side * TIP_ANGLE)
        }
        _ => (m.speed, m.slip, tip_side(start_lean) * TIP_ANGLE),
    };
    let steering = m.steering;
    let mut suspension = m.suspension;
    suspension.pitch = suspension.grade + wrap_angle(suspension.pitch - suspension.grade);
    suspension.pitch_mode = PitchMode::Grounded;
    suspension.pitch_rate = 0.0;
    suspension.peak_rel_pitch = 0.0;
    ride.downed.insert(
        m.root,
        DownedBike {
            pos: m.pos,
            yaw: m.yaw,
            speed,
            slip,
            start_lean,
            target_lean,
            tip_elapsed: 0.0,
            suspension,
            spin: m.wheel_spin[1],
            wheel_speed: pre_speed,
            wheels: m.wheels,
            steering,
        },
    );
    steering
}

/// Throws the mounted rider off by `knock` through the crash path; false when not
/// mounted or the hit is too weak.
fn knock_mounted(ride: &mut RideToggle, rider: &mut Rider, knock: RideKnock) -> bool {
    if !knock.knocks_off() {
        return false;
    }
    let Some(m) = ride.mounted.as_ref() else {
        return false;
    };
    let pre_yaw = m.yaw;
    let pre_speed = m.speed;
    let pre_linvel =
        bike_horizontal_velocity(m.yaw, m.slip, m.speed, m.flight_yaw) + Vec3::Z * m.suspension.vz;
    let pre_angvel = bike_angular_velocity(m.yaw, m.yaw_rate, m.bank.velocity, m.pitch_rate);
    let start_lean = m.pose.lean + m.wobble.lean();
    let lost = pre_linvel.length();
    if let Some((node, rest)) = crash_mounted(
        ride,
        &mut rider.seat,
        rider.player.as_deref_mut(),
        rider.phys.as_deref_mut(),
        rider.script.as_deref_mut(),
        rider.fell.as_deref_mut(),
        CrashSnapshot {
            yaw: pre_yaw,
            speed: pre_speed,
            linvel: pre_linvel,
            angvel: pre_angvel,
            start_lean,
            lost,
            hurts: lost,
            kind: CrashKind::Knock(knock),
        },
    ) {
        rider.commands.queue(move |world: &mut World| {
            if let Some(mut tf) = world.get_mut::<Transform>(node) {
                tf.rotation = rest;
            }
        });
    }
    true
}

/// Tells combat whether the player drives a bike ([`crate::combat::HitFeedback::on_bike`]), with the ride
/// switched off too.
fn tell_combat(ride: Res<RideToggle>, feedback: Option<ResMut<crate::combat::HitFeedback>>) {
    if let Some(mut feedback) = feedback.filter(|f| f.on_bike != ride.is_mounted()) {
        feedback.on_bike = ride.is_mounted();
    }
}

/// The hits combat queued for the ride: the first that throws a mounted rider off does.
fn knock_off(
    tokens: Query<&crate::vehicle_custom::VehicleHandleToken>,
    mut ride: ResMut<RideToggle>,
    mut rider: Rider,
) {
    let Some(feedback) = rider.feedback.as_mut() else { return };
    if feedback.ride_knocks.is_empty() {
        return;
    }
    let knocks = std::mem::take(&mut feedback.ride_knocks);
    if rider.vehicles.as_deref().is_some_and(|b| b.ride_in_transit()) {
        return;
    }
    let limits = ride.mounted_root()
        .and_then(|root| ride_limits(root, rider.vehicles.as_deref(), &tokens));
    for mut knock in knocks {
        // Damage and an independent throw can both land after this blast
        // but before the next fixed step. Do not crash the bike and launch
        // its passenger for a rider who can no longer take this knockdown.
        if knock.kind == KnockKind::Explosion && (rider.player_fallen()
            || rider.script.as_deref().and_then(|s| s.rt.as_ref())
                .is_some_and(|rt| !rt.game.can_knock_down(FormId::PLAYER_REF)))
        {
            continue;
        }
        if let Some(t) = limits {
            if !knock.passes_limits(t) {
                continue;
            }
            knock.knockdown = true;
        }
        if ride.mounted.is_none() {
            break;
        }
        if knock_mounted(&mut ride, &mut rider, knock) {
            break;
        }
    }
}

fn step_downed(
    time: Res<Time<Fixed>>,
    mut ride: ResMut<RideToggle>,
    mut roots: Query<&mut Transform, With<RideMesh>>,
    mut bars: Query<&mut Transform, Without<RideMesh>>,
    mut phys: Option<ResMut<PhysState>>,
) {
    if ride.downed.is_empty() {
        return;
    }
    let dt = time.delta_secs().min(MAX_DT);
    let RideToggle {
        downed, chassis, lying, ..
    } = &mut *ride;
    let mut done = Vec::new();
    for (&root_entity, bike) in downed.iter_mut() {
        let Ok(mut root) = roots.get_mut(root_entity) else {
            done.push(root_entity);
            continue;
        };
        let prev_tip_elapsed = bike.tip_elapsed;
        let prev_lean = bike.lean();
        let coast_speed = bike.speed;
        let _ = bike.step_tip_and_spin(dt);
        let next_tip_elapsed = bike.tip_elapsed;
        let chassis_id = chassis.get(&root_entity).copied();
        let mut tip_outcome = TipOutcome::Clear;
        // Still tipping off an edge or sliding down a slope: not at rest yet.
        let mut unstable = false;
        if let Some(p) = phys.as_deref_mut() {
            let start = bike.pos;
            let old_yaw = bike.yaw;
            let pitch = bike.suspension.pitch;
            let half_wb_u = bike.suspension.half_wheelbase_u();
            let gravity = p.world.params.gravity;
            let (initial, normal, _) =
                axle_road_with_normal(p, start, old_yaw, pitch, half_wb_u, chassis_id);
            // Ground friction slows only a bike lying on ground it can rest on: in the air it
            // keeps its momentum, over an edge it pivots off, on a steep slope it slides.
            let grounded = !bike.suspension.airborne();
            let overhang = if grounded {
                let middle = probe_ground(p, start, chassis_id, 140.0);
                overhang_side(initial, middle, start.z, pitch, half_wb_u)
            } else {
                0.0
            };
            let downhill = if grounded { slope_slide_accel(normal, gravity) } else { Vec3::ZERO };
            unstable = overhang != 0.0 || downhill != Vec3::ZERO;
            if !grounded || unstable {
                bike.speed = coast_speed;
            }
            if overhang != 0.0 {
                bike.tip_off_edge(overhang, gravity, dt);
            }
            if downhill != Vec3::ZERO {
                bike.push_ground(downhill * dt);
            }
            if bike.speed != 0.0 {
                constrain_downed_slide(
                    p,
                    DownedPose { pos: start, yaw: bike.yaw, pitch, lean: prev_lean },
                    &mut bike.pos,
                    &mut bike.speed,
                    &mut bike.slip,
                    chassis_id,
                    dt,
                );
            }
            let mut road = if bike.pos == start && bike.yaw == old_yaw {
                initial
            } else {
                axle_road(p, bike.pos, bike.yaw, pitch, half_wb_u, chassis_id)
            };
            if !passable(start, &mut bike.pos, bike.yaw, pitch, half_wb_u, road) {
                road = initial;
                bike.yaw = old_yaw;
                bike.speed = 0.0;
            }
            bike.suspension.step(
                &mut bike.pos.z,
                road,
                prev_lean.clamp(-BANK_LIMIT, BANK_LIMIT),
                p.world.params.gravity,
                dt,
            );
            tip_outcome = sweep_downed_tip(
                p,
                bike,
                prev_tip_elapsed,
                next_tip_elapsed,
                chassis_id,
            );
        } else {
            bike.speed = 0.0;
            bike.suspension.comp = SAG;
        }
        let lean = bike.lean();
        root.translation = space::to_bevy(bike.pos.to_array());
        root.rotation = bike_rotation(bike.yaw, bike.suspension.pitch, lean);
        for wheel in bike.wheels.iter().flatten() {
            if let Ok(mut tf) = bars.get_mut(wheel.0) {
                tf.rotation = wheel.1.rotation * Quat::from_rotation_z(bike.spin);
                tf.translation = wheel.1.translation;
            }
        }
        if !unstable
            && (bike.settled()
                || (tip_outcome == TipOutcome::BlockedWall
                    && bike.speed == 0.0
                    && bike.wheel_speed == 0.0
                    && !bike.suspension.airborne()))
        {
            done.push(root_entity);
        }
    }
    for root_entity in done {
        if let Some(bike) = downed.remove(&root_entity) {
            lying.insert(root_entity, bike.suspension.wheelbase_m);
        }
    }
}

/// The optional world resources the `drive` system reads and writes.
#[derive(bevy::ecs::system::SystemParam)]
struct DriveWorld<'w> {
    /// Upgrade data for the bike being ridden.
    custom: Option<Res<'w, crate::vehicle_custom::VehicleCustomState>>,
    /// Physics world for sweeps and ground probes.
    phys: Option<ResMut<'w, PhysState>>,
    /// The player, moved with the bike.
    player: Option<ResMut<'w, Player>>,
    /// Script state used when the rider is thrown.
    script: Option<ResMut<'w, ScriptState>>,
    /// Fall messages sent when the rider is thrown.
    fell: Option<ResMut<'w, Messages<Fell>>>,
    /// Queue of vehicle-hits-actor events.
    vehicle_hits: Option<ResMut<'w, crate::vehicle_hits::VehicleHitQueue>>,
}

#[derive(bevy::ecs::system::SystemParam)]
struct DriveVehicles<'w, 's> {
    handle_tokens: Query<'w, 's, &'static crate::vehicle_custom::VehicleHandleToken>,
    assets: Query<'w, 's, (Entity, &'static VehicleAssetName), With<RideMesh>>,
    bridge: Option<Res<'w, crate::codemod_p2d::Phase2dBridge>>,
}

fn drive(
    time: Res<Time<Fixed>>,
    mut ride: ResMut<RideToggle>,
    mut seat: ResMut<PlayerSeat>,
    mut roots: Query<&mut Transform, With<RideMesh>>,
    mut bars: Query<&mut Transform, Without<RideMesh>>,
    vehicles: DriveVehicles,
    world: DriveWorld,
) {
    let DriveVehicles { handle_tokens, assets, bridge } = vehicles;
    if bridge.as_deref().is_some_and(|b| b.ride_in_transit()) {
        return;
    }
    let DriveWorld {
        custom,
        mut phys,
        mut player,
        mut script,
        mut fell,
        mut vehicle_hits,
    } = world;
    let base_top = ride.speed_limit.unwrap_or(DEFAULT_TOP_SPEED);
    let (engine_stage, armor_tier) = ride
        .mounted
        .as_ref()
        .and_then(|m| {
            let cs = custom.as_deref()?;
            handle_tokens
                .get(m.root)
                .ok()
                .and_then(|t| cs.get_by_token(t.0))
                .or_else(|| cs.get_by_key("moto-bike"))
                .map(|r| (r.engine_stage, r.armor_tier))
        })
        .unwrap_or((0, 0));
    let (top, accel_mult) =
        crate::vehicle_custom::apply_bike_upgrades(base_top, 1.0, engine_stage, armor_tier);
    let bike = ride
        .mounted
        .as_ref()
        .and_then(|m| ride.chassis.get(&m.root).copied());
    let pillion_occ = ride
        .mounted
        .as_ref()
        .and_then(|m| ride.pillion.get(&m.root).copied());
    let (lean_limits, landing_rebound) = (ride.lean_limits, ride.landing_rebound);
    let handling = ride.handling;
    let mod_rider = ride.rider_style.is_some();
    if seat.hold.is_none() || seat.on.is_some() {
        return;
    }
    let mut touched_down = None;
    let crash_payload = {
        let wobble_limits = ride.wobble_limits;
        let Some(m) = ride.mounted.as_mut() else {
            return;
        };
        let Ok(mut root) = roots.get_mut(m.root) else {
            return;
        };
        let (start, old) = (m.pos, m.yaw);
        let dt = time.delta_secs().min(MAX_DT);
        let pitch = m.suspension.pitch;
        let half_wb_u = m.suspension.half_wheelbase_u();
        let feel = bridge.as_deref()
            .and_then(|b| b.ride_feel(handle_tokens.get(m.root).ok()?.0))
            .unwrap_or_default();
        m.suspension.feel = feel;
        m.suspension.handling = handling;
        if m.bounce_left > 0.0 {
            m.bounce_left -= dt;
            m.suspension.feel.damping *= 1.0 - m.bounce;
        }
        m.give = give_step(m.give, dt);
        m.contacts = default();
        let (initial, initial_normal, initial_hits) = phys
            .as_deref_mut()
            .map(|p| axle_road_with_normal(p, start, old, pitch, half_wb_u, bike))
            .unwrap_or(([None; 2], Vec3::Z, [None; 2]));
        let rear_terrain =
            initial_hits[1].is_some_and(|hit| matches!(hit.owner, fnv_phys::Owner::Terrain { .. }));
        let was_airborne = m.suspension.airborne();
        let saved_flight_yaw = m.flight_yaw;
        let impact_vz = m.suspension.vz;
        m.suspension.comp = m
            .suspension
            .compression(initial, start.z, (pitch.cos() * m.pose.lean.cos()).max(0.25));
        let entered_air = !was_airborne && m.suspension.airborne();
        if entered_air {
            m.air_yaw_rate = m.yaw_rate.clamp(-AIR_MAX_YAW_RATE, AIR_MAX_YAW_RATE);
            m.air_start_pitch = m.suspension.pitch;
            m.air_flips = 0;
            m.stunt_log_timer = 1.0;
            if handling.air > 0.0 {
                m.suspension.pitch_rate = m
                    .suspension
                    .pitch_rate
                    .clamp(-AIR_ENTRY_PITCH_RATE, AIR_ENTRY_PITCH_RATE);
            }
        }
        let limits = ride_limits(m.root, bridge.as_deref(), &handle_tokens);
        let previous_speed = m.speed;
        let limit = bridge
            .as_ref()
            .and_then(|b| {
                ride_power_key(m.root, b, &handle_tokens, &assets).map(|key| b.ride_power(&key))
            })
            .unwrap_or(1.0);
        let mut controls = m.controls.limited(m.speed, limit);
        if m.stand.as_ref().is_some_and(Settle::lying) {
            controls = default();
        }
        if m.throttle_cut > 0.0 {
            controls.gas = 0.0;
            m.throttle_cut = (m.throttle_cut - dt).max(0.0);
        }
        let (reversing, clutch_pop) = m.assist.step(m.speed, controls, dt);
        let is_up = m.suspension.is_up();
        let grounded = !m.suspension.airborne();
        let burning = m.burnout.held(handling.burn, &mut controls, m.speed, grounded);
        if m.suspension.airborne() {
            // No tyre forces in flight, including drag and braking.
            let (distance, _) = airborne_motion(m.speed, controls, top, dt);
            // A brief hop (a bump, a dip downhill) is not a jump: steering does not roll or
            // yaw the bike in it, and roll carried from the road settles instead of growing.
            m.air_elapsed += dt;
            let air_steer = if m.air_elapsed < AIR_CONTROL_DELAY {
                m.bank.velocity *= (-SHORT_HOP_ROLL_DAMPING * dt).exp();
                0.0
            } else {
                air_steer_from_stick(controls.steer, controls.weight_shift)
            };
            let share = if handling.air > 0.0 { handling.air } else { 1.0 };
            step_air_angles(&mut m.yaw, &mut m.air_yaw_rate, &mut m.bank, air_steer * share, dt);
            if handling.air > 0.0 {
                let roll = AIR_MAX_ROLL_RATE * share;
                let turn = AIR_MAX_YAW_RATE * share;
                m.bank.velocity = m.bank.velocity.clamp(-roll, roll);
                m.air_yaw_rate = m.air_yaw_rate.clamp(-turn, turn);
                let lean = wrap_angle(m.bank.angle);
                if air_steer == 0.0 && lean.abs() < 60_f32.to_radians() {
                    m.bank.angle = lean * (-AIR_LEVEL_RATE * dt).exp();
                }
            }
            let heading = *m.flight_yaw.get_or_insert(old);
            m.slide = Slide::default();
            m.pos += Vec3::new(heading.cos(), heading.sin(), 0.0) * distance;
        } else if burning {
            m.air_elapsed = 0.0;
            m.flight_yaw = None;
            m.slip = 0.0;
            m.slide = Slide::default();
            m.bank.stand_up(dt);
            m.burnout.step(handling.burn, controls.steer, (&mut m.pos, &mut m.yaw, &mut m.speed), half_wb_u, dt);
        } else {
            m.air_elapsed = 0.0;
            m.flight_yaw = None;
            let gravity = phys.as_deref().map_or(686.0, |p| p.world.params.gravity);
            let mut drive_controls = controls;
            if controls.handbrake {
                // Rear handbrake locks only the rear wheel: cut throttle, avoid front stoppie.
                drive_controls.gas = 0.0;
            }
            drive_controls.brake *= m.suspension.brake_share();
            m.bank.limits = lean_limits;
            m.bank.handling = handling;
            m.bank.integrate_scaled(
                gravity,
                &mut m.pos,
                &mut m.yaw,
                &mut m.speed,
                RideStep {
                    controls: drive_controls,
                    reversing,
                    up: is_up,
                    top,
                    accel_mult,
                    feel,
                    dt,
                },
            );
            // Add only the turn-induced slip. The clear sweep below restores grip
            // exponentially, including when the rear leaves terrain or input stops.
            if rear_terrain && m.suspension.comp[1] > 0.0 && !controls.handbrake && !is_up {
                m.slip = terrain_slip(m.slip, controls.steer, m.speed, top, feel, dt);
            }
            m.slide.apply(controls, handling, &mut m.speed, &mut m.yaw, &mut m.slip, dt);
        }
        let pre_yaw = m.yaw;
        let pre_speed = m.speed;
        let pre_slip = m.slip;
        let pre_yaw_rate = if dt > 0.0 { (pre_yaw - old) / dt } else { 0.0 };
        m.yaw_rate = pre_yaw_rate;
        let pre_linvel = bike_horizontal_velocity(pre_yaw, pre_slip, pre_speed, m.flight_yaw)
            + Vec3::Z * impact_vz;
        let mut pre_angvel =
            bike_angular_velocity(pre_yaw, pre_yaw_rate, m.bank.velocity, m.pitch_rate);
        let direction = m.speed.signum();
        if m.speed != 0.0 {
            static ON: std::sync::Once = std::sync::Once::new();
            ON.call_once(|| info!("mod ride: movement on"));
        }
        let mut crash_lost = None;
        let mut crash_hurts = None;
        let mut crash_kind = CrashKind::Impact;
        if let Some(p) = phys.as_deref_mut() {
            if m.speed == 0.0 {
                m.slip = 0.0;
            }
            let incoming = m.speed.abs();
            let landing = was_airborne || m.bounce_left > 0.3;
            let clearance = if landing { LANDING_CLEARANCE } else { STEP_HEIGHT };
            m.sweep = constrain_with_pillion(
                p,
                (start, old),
                &mut m.pos,
                &mut m.yaw,
                &mut m.speed,
                ([bike, pillion_occ], FormId::PLAYER_REF.0, clearance, m.suspension.grade),
                &mut m.slip,
            );
            // Sweep the motorcycle hull against NPCs/creatures along the step (excluding rider).
            if incoming
                >= crate::vehicle_hits::MIN_IMPACT_SPEED_MPS
                    * crate::vehicle_hits::UNITS_PER_METRE
            {
                if let Some(hits_q) = vehicle_hits.as_deref_mut() {
                    let [half_f, half_r, half_u] = HALF;
                    let z_off = Vec3::Z * half_u;
                    let swept = p.world.sweep_actors_box(
                        (start + z_off).to_array(),
                        (m.pos + z_off).to_array(),
                        [m.yaw.cos(), m.yaw.sin()],
                        [half_f, half_r, half_u],
                        Some(fnv_sim::FormId::PLAYER_REF.0),
                    );
                    let vel_mps = (pre_linvel / crate::vehicle_hits::UNITS_PER_METRE).to_array();
                    for hit in swept {
                        if Some(hit.actor_id) == pillion_occ {
                            continue;
                        }
                        hits_q.pending.push(crate::vehicle_hits::PendingVehicleHit {
                            source: crate::vehicle_hits::VehicleHitSource::Motorcycle,
                            vehicle_label: "motorcycle".to_owned(),
                            vehicle_mass_kg: crate::vehicle_hits::BIKE_MASS_KG,
                            vehicle_vel_mps: vel_mps,
                            actor_id: hit.actor_id,
                            attacker: Some(fnv_sim::FormId::PLAYER_REF),
                            point: hit.point,
                            normal: hit.normal,
                        });
                    }
                }
            }
            let mut kick = 0.0_f32;
            let mut impact_normal_loss = 0.0_f32;
            if let Sweep::Hit(_, normal_lost, hit) | Sweep::Loose(_, normal_lost, _, hit) = &m.sweep {
                let lost = (incoming - m.speed.abs()).max(0.0);
                if limits.is_none() || hit.throws() {
                    impact_normal_loss = *normal_lost;
                }
                if m.contact.replace(hit.owner) != Some(hit.owner) {
                    info!(
                        "mod ride: impact lost={lost:.1} incoming={incoming:.1} normal_loss={impact_normal_loss:.1} normal={:.3?} owner={:?}",
                        hit.normal, hit.owner
                    );
                    kick = lost;
                    // A heavy loose thing shakes the bars.
                    if let Sweep::Loose(_, _, mass, _) = m.sweep {
                        let side = if m.bank.angle.abs() > 1e-3 { m.bank.angle.signum() } else { 1.0 };
                        let jolt = (mass / LOOSE_THROWS).min(1.0) * (lost / 200.0).min(1.0);
                        m.bank.velocity = (m.bank.velocity + jolt * 2.5 * side).clamp(-3.0, 3.0);
                    }
                }
                if lost > 400.0 {
                    m.throttle_cut = 0.4;
                }
            } else if matches!(m.sweep, Sweep::Clear(_)) {
                m.contact = None;
                if !was_airborne {
                    // Tyres gradually recover grip after a slide.
                    m.slip *= (-4.0 * dt).exp();
                }
            }
            let (mut road, mut road_normal, mut hits) = if m.pos == start && m.yaw == old {
                (initial, initial_normal, initial_hits)
            } else {
                axle_road_with_normal(p, m.pos, m.yaw, pitch, half_wb_u, bike)
            };
            if !was_airborne
                && !m.suspension.airborne()
                && !passable(start, &mut m.pos, m.yaw, pitch, half_wb_u, road)
            {
                road = initial;
                road_normal = initial_normal;
                hits = initial_hits;
                m.yaw = old;
                m.speed = 0.0;
                m.sweep = Sweep::Steep;
            }
            static ON: std::sync::Once = std::sync::Once::new();
            ON.call_once(|| {
                info!("mod ride: suspension on");
                info!("mod ride: gravity on");
            });
            m.pose.lean = m.bank.angle;
            let stopping = comes_to_rest(m.speed, previous_speed);
            let hit = if stopping && !m.suspension.airborne() && !m.suspension.is_up() {
                foot_ground(p, m.pos, m.pose.pegs[0], Quat::from_rotation_z(m.yaw) * Vec3::Y, bike)
            } else {
                None
            };
            // Carry the retracting foot with the bike during a hard launch.
            if hit.is_none() {
                if let Some(foot) = &mut m.stop.ground {
                    *foot += m.pos - start;
                }
            }
            m.stop.step(hit, dt);
            m.pose.lean += (REST_BANK - m.pose.lean) * m.stop.blend();
            if let Some(settle) = &mut m.stand {
                let k = settle.step(dt);
                if !settle.lying() {
                    m.pose.lean = settle.from + (m.pose.lean - settle.from) * k;
                }
                if k >= 1.0 {
                    m.stand = None;
                }
            }
            let flown = (
                m.suspension.pitch,
                m.suspension.pitch_rate,
                m.suspension.pitch_mode,
            );
            let pitch_outcome = m.suspension.step_with_pitch(
                &mut m.pos.z,
                road,
                PitchInput {
                    // A burnout lifts neither wheel.
                    gas: if burning { 0.0 } else { controls.gas },
                    brake: if burning { 0.0 } else { controls.brake },
                    weight_shift: if burning { 0.0 } else { controls.weight_shift },
                    speed: previous_speed,
                    top_speed: top,
                    clutch_pop,
                    lean: m.pose.lean,
                    flying: was_airborne,
                },
                p.world.params.gravity,
                dt,
            );
            // Reuse the accepted suspension rays, including the steep-step rollback.
            // A ray may see the ground well below an unloaded wheel.
            for (i, hit) in hits.into_iter().enumerate() {
                if let Some(hit) = hit.filter(|_| m.suspension.comp[i] > 0.0) {
                    let axle = if i == 0 { half_wb_u } else { -half_wb_u };
                    let steer = if i == 0 { m.angle } else { 0.0 };
                    let lateral = wheel_lateral(m.speed, m.slip, m.yaw_rate, axle * pitch.cos(), steer);
                    let locked = i == 1 && controls.handbrake;
                    m.contacts[i] = fnv_codemod::phase2d::RideWheel {
                        grounded: true,
                        point: hit.point,
                        slip: if burning && i == 1 { 1.0 } else { wheel_slip(m.speed, lateral, locked) },
                        surface: p.world.wheel_material(&hit).1.as_str(),
                    };
                }
            }
            m.pitch_rate = m.suspension.pitch_rate;
            if !was_airborne && !entered_air && m.suspension.airborne() {
                m.air_yaw_rate = m.yaw_rate.clamp(-AIR_MAX_YAW_RATE, AIR_MAX_YAW_RATE);
                m.air_start_pitch = m.suspension.pitch;
                m.air_flips = 0;
                m.stunt_log_timer = 1.0;
            }
            if m.suspension.airborne() {
                let turns = ((m.suspension.pitch - m.air_start_pitch).abs() + 1e-3)
                    / std::f32::consts::TAU;
                m.air_flips = m.air_flips.max(turns.floor() as u32);
            }
            if pitch_outcome.landing_kick > 0.0 {
                kick = kick.max(pitch_outcome.landing_kick * (1.0 - feel.landing_absorption));
            }
            let landed_from_air = was_airborne && !m.suspension.airborne();
            let fall_speed = if landed_from_air {
                (-impact_vz).max(0.0)
            } else {
                0.0
            };
            let mut air_landing_crash = false;
            if landed_from_air {
                // The pitch step may already have eased the bike toward the ground it
                // met. Judge the landing on the attitude it flew in with; easing starts
                // next frame.
                (
                    m.suspension.pitch,
                    m.suspension.pitch_rate,
                    m.suspension.pitch_mode,
                ) = flown;
                m.pitch_rate = m.suspension.pitch_rate;
                let landing_flight = saved_flight_yaw.or(m.flight_yaw);
                let air_landing = evaluate_air_landing(
                    m.yaw,
                    m.suspension.pitch,
                    m.pose.lean,
                    landing_flight,
                    previous_speed,
                    road_normal,
                );
                air_landing_crash = landing_crash(&air_landing, fall_speed, &handling, limits);
                touched_down = Some(fall_speed);
                let status = if air_landing_crash { "crash" } else { "clean" };
                if air_landing_crash {
                    info!("mod ride: crash cause=landing nose_up={} most_deg={:.0} fall_speed={fall_speed:.0} most_fall={:.0}",
                        air_landing.nose_up, handling.land.to_degrees(), limits.map_or(0.0, |t| t.max_land_fall_speed));
                }
                info!(
                    "mod ride: landing {status} pitch_err={:.1} lean_err={:.1} fall_speed={:.0} yaw_err={:.1}",
                    air_landing.pitch_err.to_degrees(),
                    air_landing.lean_err.to_degrees(),
                    fall_speed,
                    air_landing.yaw_err.to_degrees(),
                );
                if !air_landing_crash {
                    let counted = m.suspension.pitch;
                    m.suspension.pitch = m.suspension.grade
                        + wrap_angle(m.suspension.pitch - m.suspension.grade);
                    // The whole turns leave the drawn pitch too.
                    let turns = m.suspension.pitch - counted;
                    if let Some(before) = &mut m.before_step {
                        before.2 += turns;
                    }
                    let retained = 1.0 - feel.landing_absorption;
                    let road_vz = previous_speed * m.suspension.grade.tan();
                    if retained < 1.0 {
                        m.suspension.vz = road_vz + (m.suspension.vz - road_vz) * retained;
                    }
                    m.suspension.pitch_rate = m.suspension.landed_spin(retained);
                    m.pitch_rate = m.suspension.pitch_rate;
                    m.bank.angle = wrap_angle(m.bank.angle);
                    m.bank.velocity *= 0.25 * retained;
                    m.pose.lean = m.bank.angle;
                    m.suspension.settle(&mut m.pos.z, road, m.pose.lean);
                    m.suspension.land_nose(fall_speed);
                    m.give = land_give(m.give, fall_speed);
                    if let Some(fy) = landing_flight {
                        m.slip = wrap_angle(fy - m.yaw);
                    }
                    m.flight_yaw = None;
                    m.air_yaw_rate = 0.0;
                    m.air_flips = 0;
                }
            }
            if fall_speed > 0.0 {
                kick = kick.max(fall_speed * (1.0 - feel.landing_absorption));
                m.bounce = landing_bounce(landing_rebound, fall_speed);
                m.bounce_left = 0.8;
            }
            if kick > 0.0 {
                m.motion.land(-kick);
            }
            let flip = match limits {
                // Only the ground throws the rider; the landing check owns the touchdown.
                _ if handling.fall > 0.0 => {
                    let lift = m.suspension.rel_pitch();
                    let over = lift.abs().max(m.pose.lean.abs()) >= handling.fall;
                    (over && !landed_from_air && !m.suspension.airborne()).then_some(
                        if lift < 0.0 { FlipKind::Stoppie } else { FlipKind::Wheelie },
                    )
                }
                Some(t) => tuned_flip(m.suspension.pitch, m.pose.lean, t),
                // The air landing check above owns the touchdown frame.
                None => pitch_outcome.flip.filter(|_| !landed_from_air),
            };
            if let Some(flip_kind) = flip {
                info!("mod ride: crash cause=flip pitch={:.1} lean={:.1}",
                    m.suspension.pitch.to_degrees(), m.pose.lean.to_degrees());
                crash_kind = CrashKind::Flip(flip_kind);
                crash_lost = Some(pre_linvel.length().max(CRASH_IMPACT_SPEED));
                pre_angvel = bike_angular_velocity(
                    pre_yaw,
                    pre_yaw_rate,
                    m.bank.velocity,
                    m.suspension.pitch_rate,
                );
            } else if air_landing_crash {
                crash_kind = CrashKind::Impact;
                crash_hurts = limits.map(|_| landing_hurts(pre_linvel));
                crash_lost = Some(
                    pre_linvel
                        .length()
                        .max(fall_speed)
                        .max(CRASH_IMPACT_SPEED),
                );
                pre_angvel = bike_angular_velocity(
                    pre_yaw,
                    m.air_yaw_rate,
                    m.bank.velocity,
                    m.suspension.pitch_rate,
                );
            } else if limits.is_none() && pitch_outcome.landing_crash {
                info!(
                    "mod ride: crash cause=pitch-slam rate={:.1}",
                    pitch_outcome.landing_rate
                );
                crash_kind = CrashKind::Impact;
                let land_v = pitch_outcome.landing_rate * half_wb_u;
                crash_lost = Some(land_v.max(pre_linvel.length()).max(CRASH_IMPACT_SPEED));
                pre_angvel = bike_angular_velocity(
                    pre_yaw,
                    pre_yaw_rate,
                    m.bank.velocity,
                    pitch_outcome.landing_signed_rate,
                );
            } else {
                // Air landings were already judged by `landing_throws_rider` above.
                let fall = if landed_from_air { 0.0 } else { fall_speed };
                let loose = match m.sweep {
                    Sweep::Loose(_, _, mass, _) => Some(mass),
                    _ => None,
                };
                // A loose thing throws only when heavy, by the speed it took: nothing to be head-on with.
                let struck = if loose.is_some_and(|mass| mass < LOOSE_THROWS) { 0.0 } else { impact_normal_loss };
                crash_lost = match limits {
                    Some(t) if loose.is_some() => (struck > 0.0 && struck >= t.min_impact_speed).then_some(struck),
                    Some(t) => tuned_impact(struck, incoming, t),
                    None => crash_trigger(struck, fall),
                };
                if crash_lost.is_some() {
                    info!(
                        "mod ride: crash cause=impact normal_loss={impact_normal_loss:.0} fall={fall:.0}"
                    );
                } else {
                    m.sweep.wobble(&mut m.wobble, impact_normal_loss, wobble_limits, m.yaw, dt);
                }
            }
        } else {
            m.pos = start;
            m.yaw = old;
            m.speed = 0.0;
            m.sweep = Sweep::Error;
        }
        if crash_lost.is_none()
            && m.wobble.step(m.controls.steer, m.controls.gas, m.speed, m.suspension.airborne(), dt)
        {
            crash_kind = CrashKind::Impact;
            crash_lost = Some(pre_linvel.length().max(CRASH_IMPACT_SPEED));
            info!("mod ride: crash cause=wobble lean={:.1}", (m.pose.lean + m.wobble.lean()).to_degrees());
        }
        if let Some(lost) = crash_lost {
            // Every crash starts from the visible wobble, including a harder follow-up hit.
            let start_lean = m.pose.lean + m.wobble.lean();
            let delta = m.pos - start;
            root.translation = space::to_bevy(m.pos.to_array());
            root.rotation = bike_rotation(m.yaw, m.suspension.pitch, start_lean);
            m.pose.bike_origin += delta;
            m.pose.rider += delta;
            m.pose.eye += delta;
            for grip in m.pose.grips.iter_mut().flatten() {
                *grip += delta;
            }
            for peg in m.pose.pegs.iter_mut().flatten() {
                *peg += delta;
            }
            if let Some((pt, _)) = &mut m.pose.left_ground {
                *pt += delta;
            }
            m.pose.heading = (FRAC_PI_2 - m.yaw).rem_euclid(std::f32::consts::TAU);
            m.pose.pitch = m.suspension.pitch;
            m.pose.bike_frame = bike_frame_from_rotation(root.rotation);
            Some(CrashSnapshot {
                yaw: pre_yaw,
                speed: pre_speed,
                linvel: pre_linvel,
                angvel: pre_angvel,
                start_lean,
                lost,
                hurts: crash_hurts.unwrap_or(lost),
                kind: crash_kind,
            })
        } else {
            if m.suspension.airborne() {
                m.stunt_log_timer += dt;
                if m.stunt_log_timer >= 1.0 {
                    m.stunt_log_timer -= 1.0;
                    info!(
                        "mod ride: air pitch={:.1} roll={:.1} flips={}",
                        wrap_angle(m.suspension.pitch).to_degrees(),
                        wrap_angle(m.pose.lean).to_degrees(),
                        m.air_flips,
                    );
                }
            } else if m.suspension.is_wheelie() {
                m.stunt_log_timer += dt;
                if m.stunt_log_timer >= 1.0 {
                    m.stunt_log_timer -= 1.0;
                    info!(
                        "mod ride: wheelie pitch={:.1} balance={:.1}",
                        m.suspension.rel_pitch().to_degrees(),
                        m.suspension.wheelie_balance(controls.weight_shift).to_degrees(),
                    );
                }
            } else if m.suspension.is_stoppie() {
                m.stunt_log_timer += dt;
                if m.stunt_log_timer >= 1.0 {
                    m.stunt_log_timer -= 1.0;
                    info!(
                        "mod ride: stoppie pitch={:.1} balance={:.1}",
                        (-m.suspension.rel_pitch()).to_degrees(),
                        m.suspension.stoppie_balance(controls.weight_shift).to_degrees(),
                    );
                }
            } else {
                m.stunt_log_timer = 1.0;
            }
            let travel = (m.pos - start).truncate().length();
            if travel > 0.0 {
                static ON: std::sync::Once = std::sync::Once::new();
                ON.call_once(|| info!("mod ride: animation on"));
            }
            for i in 0..2 {
                if burning && m.suspension.comp[i] > 0.0 {
                    m.wheel_speed[i] = if i == 1 { BURN_SPIN } else { 0.0 };
                    m.wheel_spin[i] = wheel_angle(m.wheel_spin[i], m.wheel_speed[i] * dt);
                } else if i == 1 && controls.handbrake && m.suspension.comp[i] > 0.0 {
                    // Handbrake locks the rear wheel.
                    m.wheel_speed[i] = 0.0;
                } else if m.suspension.comp[i] > 0.0 {
                    m.wheel_speed[i] = m.speed;
                    m.wheel_spin[i] = wheel_angle(m.wheel_spin[i], direction * travel);
                } else {
                    if i == 1 && controls.gas > 0.0 {
                        m.wheel_speed[i] =
                            (m.wheel_speed[i] + controls.gas * ACCEL * dt).min(top);
                    } else if controls.brake > 0.0 {
                        let decel = (AIRBORNE_WHEEL_SPIN_DECEL + controls.brake * BRAKE_DECEL) * dt;
                        if m.wheel_speed[i].abs() <= decel {
                            m.wheel_speed[i] = 0.0;
                        } else {
                            m.wheel_speed[i] -= m.wheel_speed[i].signum() * decel;
                        }
                    } else {
                        let decel = AIRBORNE_WHEEL_SPIN_DECEL * dt;
                        if m.wheel_speed[i].abs() <= decel {
                            m.wheel_speed[i] = 0.0;
                        } else {
                            m.wheel_speed[i] -= m.wheel_speed[i].signum() * decel;
                        }
                    }
                    m.wheel_spin[i] = wheel_angle(m.wheel_spin[i], m.wheel_speed[i] * dt);
                }
            }
            for (i, wheel) in m.wheels.iter().enumerate() {
                let Some(&(node, rest)) = wheel.as_ref() else {
                    continue;
                };
                if let Ok(mut tf) = bars.get_mut(node) {
                    tf.rotation = rest.rotation * Quat::from_rotation_z(m.wheel_spin[i]);
                    tf.translation = rest.translation
                        + Vec3::Y * (m.suspension.comp[i] - m.suspension.sag(i) + m.give[0][0])
                            / root.scale.y.max(f32::EPSILON);
                }
            }
            let steer_visual = if m.suspension.is_up() {
                m.controls.steer * WHEELIE_STEER_SCALE
            } else {
                m.controls.steer
            };
            m.angle = steer_angle(m.angle, steer_visual, m.speed, dt);
            ease_bars(&mut m.bar_angle, &mut m.bar_rate, m.angle, dt);
            if let Some((node, rest)) = m.steering {
                if let Ok(mut tf) = bars.get_mut(node) {
                    if m.bar_angle != 0.0 {
                        static ON: std::sync::Once = std::sync::Once::new();
                        ON.call_once(|| info!("mod ride: steering bars on"));
                    }
                    tf.rotation = rest * Quat::from_rotation_y(bars_with_wobble(m.bar_angle, m.wobble));
                }
            }
            // The body sinks into its give; the wheels above stay where they were.
            root.translation = space::to_bevy((m.pos - Vec3::Z * m.give[0][0]).to_array());
            let idle = if m.suspension.airborne() {
                0.0
            } else {
                vibration(time.elapsed_secs(), m.speed)
            };
            if idle != 0.0 {
                static ON: std::sync::Once = std::sync::Once::new();
                ON.call_once(|| info!("mod ride: idle vibration on"));
            }
            root.rotation = bike_rotation(m.yaw, m.suspension.pitch, m.shown_lean() + idle + m.wobble.lean());
            m.pose.seconds = time.elapsed_secs();
            m.pose.speed_fraction = (m.speed.abs() / top.max(1.0)).min(1.0);
            let brake_pose = if previous_speed > 0.0 || !reversing {
                controls.brake
            } else {
                0.0
            };
            // A mod's rider moves first: by the lean asked for, not the one the bike has come to.
            let lean = if mod_rider { m.bank.aim } else { m.bank.angle };
            let (weight_pose_target, hang_off_target) = if m.suspension.airborne() {
                (
                    (AIR_POSE_TUCK + AIR_POSE_SHIFT_SCALE * controls.weight_shift).clamp(0.15, 1.0),
                    0.0,
                )
            } else {
                (
                    controls.weight_shift,
                    (-lean / BANK_LIMIT).clamp(-1.0, 1.0) * (1.0 - m.stop.blend()),
                )
            };
            // [owner-feel] Ease every rider pose input instead of snapping on key edges.
            m.ease.step(
                controls.gas,
                brake_pose,
                weight_pose_target,
                hang_off_target,
                if mod_rider { RIDER_LEAD_TIME } else { POSE_EASE_TIME },
                dt,
            );
            m.pose.throttle = m.ease.throttle.x;
            m.pose.brake = m.ease.brake.x;
            m.pose.weight_shift = m.ease.weight_shift.x;
            m.pose.hang_off = m.ease.hang_off.x;
            None
        }
    };
    if let Some(fall) = touched_down {
        ride.landing_fall = fall;
    } else if ride.mounted.as_ref().is_some_and(|m| m.suspension.airborne()) {
        ride.landing_fall = 0.0;
    }
    if let Some(snapshot) = crash_payload {
        if let Some((node, rest)) = crash_mounted(
            &mut ride,
            &mut seat,
            player.as_deref_mut(),
            phys.as_deref_mut(),
            script.as_deref_mut(),
            fell.as_deref_mut(),
            snapshot,
        ) {
            if let Ok(mut tf) = bars.get_mut(node) {
                tf.rotation = rest;
            }
        }
    }
}

// Ignore chassis proxies for picking. Use the normal activation ray and the
// visible primitive bounds, stopping at nearer world geometry or a picked ref.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Bikes<'w, 's> {
    roots: Query<
        'w,
        's,
        (
            Entity,
            &'static RideMesh,
            &'static Transform,
            &'static Visibility,
        ),
    >,
    children: Query<'w, 's, &'static Children>,
    bounds: Query<
        'w,
        's,
        (
            &'static Aabb,
            &'static GlobalTransform,
            &'static InheritedVisibility,
        ),
    >,
    nodes: Query<'w, 's, (&'static Transform, &'static ChildOf)>,
    mesh_handles: Query<'w, 's, &'static Mesh3d>,
    handle_tokens: Query<'w, 's, &'static crate::vehicle_custom::VehicleHandleToken>,
    meshes: Option<Res<'w, Assets<Mesh>>>,
}

#[derive(Clone, Copy)]
pub(crate) struct DoorRide {
    pub root: Entity,
    pub token: HandleToken,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub half: Vec3,
    pub chassis: Option<u32>,
    pub seat: [f32; 3],
    pub passenger: Option<(u32, [f32; 3])>,
    pub driver: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BikeSeats {
    pub root: Entity,
    pub actor: u32,
    pub generation: u32,
    pub rear: Option<(u32, u32)>,
}

type ConfirmedBike = (BikeSeats, u8, u32, u64);

impl RideToggle {
    /// Refresh only from the host's rebuilt seat table, never from an intent.
    pub fn confirm_gate_drivers(&mut self, mut lookup: impl FnMut(Entity, u32) -> Option<(u8, u32, u64)>) {
        for (&root, bike) in &mut self.remote_bikes {
            bike.gate_driver = lookup(root, bike.actor);
        }
    }

    pub fn awaiting_gate_driver(&self, root: Entity) -> bool {
        self.remote_bikes
            .get(&root)
            .is_some_and(|b| b.gate_wait.is_some())
    }

    /// The driver's reliable seat stream puts this after all source-side input.
    /// Even a same-world PlayerState alone cannot establish that the fade ended.
    pub fn gate_driver_ready(&mut self, root: Entity, peer: u8, door: u32, world: u32) {
        let Some(bike) = self.remote_bikes.get_mut(&root) else {
            return;
        };
        if let Some(wait) = &mut bike.gate_wait {
            if wait.driver.0 == peer && (wait.door, wait.world) == (door, world) {
                wait.ready = true;
            }
        }
    }

    /// Called only with a new pedal sample, immediately before drive_remote resets its age.
    pub fn resume_gate_driver(&mut self, root: Entity, peer: u8) -> bool {
        let Some(bike) = self.remote_bikes.get_mut(&root) else {
            return false;
        };
        let Some(wait) = &bike.gate_wait else {
            return false;
        };
        if !wait.ready
            || wait.driver.0 != peer
            || bike.gate_driver.map(|d| (d.0, d.1)) != Some(wait.driver)
        {
            return false;
        }
        bike.gate_wait = None;
        true
    }

    /// A refused or lost arrival must eventually free the bars and any host pillion.
    pub fn expire_gate_drivers(&mut self, dt: f32) -> Vec<(Entity, u8, u32)> {
        let mut expired = Vec::new();
        for (&root, bike) in &mut self.remote_bikes {
            if let Some(wait) = &mut bike.gate_wait {
                wait.elapsed += dt;
                if wait.elapsed >= GATE_DRIVER_TIMEOUT {
                    expired.push((root, wait.driver.0, wait.driver.1));
                }
            }
        }
        for &(root, ..) in &expired {
            self.release_driver(root);
        }
        expired
    }

    pub(crate) fn gate_drivers(&self) -> impl Iterator<Item = ConfirmedBike> + '_ {
        self.remote_bikes.iter().filter_map(|(&root, r)| {
            if r.gate_wait.is_some() {
                return None;
            }
            let (peer, id, raw) = r.gate_driver?;
            Some((self.gate_seats(root)?, peer, id, raw))
        })
    }

    /// Keep the lower axle on the road while the other wheel is up.
    pub(crate) fn gate_lift(&self, root: Entity) -> f32 {
        self.parked.get(&root).map_or(0., |s| s.half_wheelbase_u() * s.pitch.sin().abs())
    }

    pub(crate) fn gate_seats(&self, root: Entity) -> Option<BikeSeats> {
        let driver = self.remote_bikes.get(&root)?;
        if !self.enabled || self.coop_guest || driver.actor == FormId::PLAYER_REF.0
            || driver.stand.as_ref().is_some_and(Settle::lying)
            || !self.parked.contains_key(&root)
        {
            return None;
        }
        let rear = match self.pillion(root) {
            Some(id) if id == driver.actor => return None,
            Some(id) if id == FormId::PLAYER_REF.0
                && (self.host_pillion_root() != Some(root) || !self.host_pillion_live()) => return None,
            Some(id) => Some((id, self.passenger_generation(root)?)),
            None => None,
        };
        Some(BikeSeats { root, actor: driver.actor, generation: driver.generation, rear })
    }

    fn guest_at_bars(&self, root: Entity) -> bool {
        self.coop_guest && !self.leaving && self.local_pillion == Some(root)
            && self.guest_driver_speed.is_some()
            && self.drivers_elsewhere.get(&root) == Some(&FormId::PLAYER_REF.0)
    }

    fn turn_remote_at_gate(
        &mut self,
        root: Entity,
        rotation: Quat,
        seat: (u8, u32),
        door: u32,
        world: u32,
    ) {
        let Some(driver) = self.remote_bikes.get_mut(&root) else { return };
        let yaw = bike_angles(rotation).0;
        let turn = yaw - driver.yaw.unwrap_or(yaw);
        driver.yaw = Some(yaw);
        driver.flight_yaw = driver.flight_yaw.map(|a| a + turn);
        driver.last_rotation = Some(rotation);
        driver.waiting_for_road = false;
        driver.stop.ground = None;
        driver.gate_wait = Some(GateWait {
            driver: seat,
            door,
            world,
            elapsed: 0.0,
            ready: false,
        });
        // Keep signed speed, weight, steering, wheel state, bank and pitch dynamics.
        // Do not refresh the input timeout on behalf of the driver.
    }
}

impl Bikes<'_, '_> {
    fn place(&self, root: Entity, mesh: &RideMesh, tf: &Transform) -> fnv_codemod::phase2d::RidePlace {
        let forward = tf.rotation * Vec3::X;
        let rider = self.marker(root, mesh.rider, tf).unwrap_or(tf.translation + Vec3::Y * 45.0);
        let rear = pillion_world_pos_bevy(tf, rider, mesh.seat_rear.and_then(|e| self.marker(root, e, tf)));
        fnv_codemod::phase2d::RidePlace {
            pos: space::to_game(tf.translation),
            rot: {
                let basis = Quat::from_rotation_x(FRAC_PI_2);
                (basis * tf.rotation * basis.inverse()).normalize().to_array()
            },
            heading: (FRAC_PI_2 - (-forward.z).atan2(forward.x)).rem_euclid(std::f32::consts::TAU),
            seats: vec![space::to_game(rider), space::to_game(rear)],
        }
    }

    pub(crate) fn door_ride(&self, ride: &RideToggle) -> Option<DoorRide> {
        let root = ride.mounted_root().or_else(|| ride.local_pillion_root())?;
        let driver = if ride.coop_guest { ride.guest_at_bars(root) } else { ride.mounted_root() == Some(root) };
        self.gate_ride(ride, root, driver)
    }

    pub(crate) fn gate_ride(&self, ride: &RideToggle, root: Entity, driver: bool) -> Option<DoorRide> {
        let token = HandleToken::new(self.handle_tokens.get(root).ok()?.0)?;
        let (_, mesh, tf, visibility) = self.roots.get(root).ok()?;
        if *visibility == Visibility::Hidden {
            return None;
        }
        // Sample in root space with the authored scale, including nested marker transforms.
        let local = Transform::from_scale(tf.scale);
        let rider = self.marker(root, mesh.rider, &local).unwrap_or(Vec3::Y * 45.);
        let rear = mesh.seat_rear.and_then(|e| self.marker(root, e, &local));
        let pillion = space::to_game(pillion_world_pos_bevy(&local, rider, rear));
        let basis = Quat::from_rotation_x(FRAC_PI_2);
        Some(DoorRide {
            root,
            token,
            pos: space::to_game(tf.translation),
            rot: (basis * tf.rotation * basis.inverse()).normalize().to_array(),
            half: Vec3::from_array(HALF),
            chassis: ride.chassis_ref(root),
            seat: if driver { space::to_game(rider) } else { pillion },
            passenger: ride.pillion(root).filter(|_| driver).map(|id| (id, pillion)),
            driver,
        })
    }

    fn pick(
        &self,
        player: &Player,
        view: &PlayerControl,
        target: &Target,
        ride: &RideToggle,
        phys: &mut PhysState,
    ) -> Option<(Entity, f32)> {
        let (eye, dir) = Crosshair::ray(view.crosshair.as_ref(), player.eye(), player.look_dir());
        let mut filter = fnv_phys::Filter::default();
        filter.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        filter.exclude.extend(phys.world.held_key());
        filter
            .exclude
            .extend(ride.chassis.values().copied().map(fnv_phys::Key::Ref));
        for (root, ..) in &self.roots {
            for id in ride.riders(root).into_iter().flatten().filter(|&id| ride.seat_left_beside(id).is_some()) {
                filter.exclude.extend([fnv_phys::Key::Actor(id), fnv_phys::Key::Character(id)]);
            }
        }
        let other = target.0.as_ref().filter(|t| !ride.chassis.values().any(|id| *id == t.form_id));
        // Somebody who sits on a bike hides the others behind them, not their own.
        let sat_on = other.and_then(|t| Some((ride.seat_left_beside(t.form_id)?, t.distance)));
        let mut nearest = other.filter(|_| sat_on.is_none()).map_or(pick::REACH, |t| t.distance.min(pick::REACH));
        if let Some(hit) = phys.ray(eye, dir, nearest, filter) {
            nearest = hit.distance;
        }
        let mut chosen = None;
        for (root, _, _, vis) in &self.roots {
            if *vis == Visibility::Hidden {
                continue;
            }
            for entity in self.children.iter_descendants(root) {
                let Ok((aabb, world, visible)) = self.bounds.get(entity) else {
                    continue;
                };
                if !visible.get() {
                    continue;
                }
                if let Some(d) = pick::ray_box(
                    space::to_bevy(eye),
                    space::to_bevy(dir),
                    &world.affine(),
                    aabb.center.into(),
                    aabb.half_extents.into(),
                ) {
                    if d < nearest && sat_on.is_none_or(|(own, at)| root == own || d < at) {
                        nearest = d;
                        chosen = Some((root, d));
                    }
                }
            }
        }
        chosen
    }

    /// The standing bike the player has their feet on: the reticle looks over it from there.
    fn underfoot(&self, player: &Player, ride: &RideToggle) -> Option<(Entity, f32)> {
        let feet = space::to_bevy(player.feet);
        self.roots
            .iter()
            .filter(|(root, _, _, vis)| **vis != Visibility::Hidden && ride.chassis.contains_key(root))
            .find(|(_, _, tf, _)| {
                let at = tf.rotation.inverse() * (feet - tf.translation);
                (tf.rotation * Vec3::Y).y > 0.7
                    && at.x.abs() < UNDERFOOT[0]
                    && at.z.abs() < UNDERFOOT[1]
                    && (UNDERFOOT[2]..UNDERFOOT[3]).contains(&at.y)
            })
            .map(|(root, ..)| (root, 0.0))
    }

    // At arm's length the third-person reticle can pass over the entire bike.
    // Offered in third person, and to a guest. Use the live replica, never the mod's cached spawn or refuel position.
    fn nearby_bike(
        &self,
        player: &Player,
        ride: &RideToggle,
        phys: &mut PhysState,
        vehicles: Option<&crate::codemod_p2d::Phase2dBridge>,
    ) -> Option<(Entity, f32)> {
        let feet = space::to_bevy(player.feet);
        let (root, tf, distance) = self.roots.iter()
            .filter(|(_, _, _, vis)| **vis != Visibility::Hidden)
            .map(|(root, _, tf, _)| (root, tf, tf.translation.distance(feet)))
            .filter(|(_, _, d)| *d <= pick::REACH)
            .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)))?;

        // Lua also receives E for car seats and trunks, independently of Activate.
        if vehicles.is_some_and(|bridge| {
            bridge.vehicles_snapshot().iter().any(|v| {
                crate::vehicle_prompt::distance_to(v, Vec3::from_array(player.feet))
                    < crate::vehicle_prompt::USE_RANGE
            })
        }) {
            return None;
        }
        let eye = player.eye();
        let middle = Vec3::from_array(space::to_game(tf.translation)) + Vec3::Z * HALF[2];
        let delta = middle - Vec3::from_array(eye);
        let mut filter = fnv_phys::Filter::default();
        filter.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        filter.exclude.extend(phys.world.held_key());
        filter.exclude.extend(ride.chassis_ref(root).map(fnv_phys::Key::Ref));
        if delta.try_normalize().is_some_and(|dir| {
            phys.ray(eye, dir.to_array(), delta.length(), filter).is_some()
        }) {
            return None;
        }
        Some((root, distance))
    }

    // FixedUpdate changed the root since the last GlobalTransform propagation.
    // Compose the current local chain, including nested nodes and model scale.
    fn marker(&self, root: Entity, mut node: Entity, tf: &Transform) -> Option<Vec3> {
        let mut at = Vec3::ZERO;
        while node != root {
            let (local, parent) = self.nodes.get(node).ok()?;
            at = local.transform_point(at);
            node = parent.parent();
        }
        Some(tf.transform_point(at))
    }

    fn local_to_root(&self, root: Entity, mut node: Entity) -> Option<Affine3A> {
        let mut chain = Affine3A::IDENTITY;
        while node != root {
            let (local, parent) = self.nodes.get(node).ok()?;
            chain = Affine3A::from_scale_rotation_translation(
                local.scale,
                local.rotation,
                local.translation,
            ) * chain;
            node = parent.parent();
        }
        Some(chain)
    }

    fn is_under(&self, root: Entity, mut node: Entity, ancestor: Entity) -> bool {
        loop {
            if node == ancestor {
                return true;
            }
            if node == root {
                return false;
            }
            let Ok((_, parent)) = self.nodes.get(node) else {
                return false;
            };
            node = parent.parent();
        }
    }

    fn sample_surface(
        &self,
        root: Entity,
        ride_mesh: &RideMesh,
        tf: &Transform,
    ) -> Option<BikeSurface> {
        let meshes = self.meshes.as_deref()?;
        let scale_m = Vec3::new(
            tf.scale.x.abs().max(1e-4),
            tf.scale.y.abs().max(1e-4),
            tf.scale.z.abs().max(1e-4),
        ) / 70.0;
        let to_metres = Affine3A::from_scale(scale_m);
        let mut triangles = Vec::new();
        for entity in std::iter::once(root).chain(self.children.iter_descendants(root)) {
            if ride_mesh
                .steer
                .is_some_and(|steer| self.is_under(root, entity, steer))
            {
                continue;
            }
            let Ok(handle) = self.mesh_handles.get(entity) else {
                continue;
            };
            let Some(mesh) = meshes.get(&handle.0) else {
                continue;
            };
            let Some(local_to_root) = self.local_to_root(root, entity) else {
                continue;
            };
            collect_mesh_triangles(mesh, to_metres * local_to_root, &mut triangles);
        }
        BikeSurface::from_triangles(&triangles)
    }

    fn wheelbase_m(&self, root: Entity, mesh: &RideMesh, tf: &Transform) -> f32 {
        let (Some(wf), Some(wr)) = (mesh.wheel_f, mesh.wheel_r) else {
            return DEFAULT_WHEELBASE_M;
        };
        let (Some(af), Some(ar)) = (self.local_to_root(root, wf), self.local_to_root(root, wr))
        else {
            return DEFAULT_WHEELBASE_M;
        };
        let scale_m = Vec3::new(
            tf.scale.x.abs().max(1e-4),
            tf.scale.y.abs().max(1e-4),
            tf.scale.z.abs().max(1e-4),
        ) / UNITS_PER_M;
        let pf = Vec3::from(af.translation) * scale_m;
        let pr = Vec3::from(ar.translation) * scale_m;
        let dist = pf.distance(pr);
        if dist.is_finite() && (0.5..=4.0).contains(&dist) {
            dist
        } else {
            DEFAULT_WHEELBASE_M
        }
    }

    fn snap(
        &self,
        m: &mut Mount,
        dt: f32,
        seat: &mut PlayerSeat,
        player: &mut Player,
        view: &mut PlayerControl,
    ) {
        let Ok((_, _, tf, _)) = self.roots.get(m.root) else {
            return;
        };
        self.snap_with(m, dt, tf, seat, player, view);
    }

    fn snap_with(
        &self,
        m: &mut Mount,
        dt: f32,
        tf: &Transform,
        seat: &mut PlayerSeat,
        player: &mut Player,
        view: &mut PlayerControl,
    ) {
        let root = m.root;
        let Ok((_, mesh, _, _)) = self.roots.get(root) else {
            return;
        };
        // [design] A lost marker leaves the feet 45 game units above the root.
        let at = self
            .marker(root, mesh.rider, tf)
            .unwrap_or(tf.translation + Vec3::Y * 45.0);
        player.feet = space::to_game(at);
        let heading = (FRAC_PI_2 - m.drawn_yaw()).rem_euclid(std::f32::consts::TAU);
        let rider = Vec3::from_array(player.feet);
        let target = |node: Option<Entity>| {
            let world = self.marker(root, node?, tf)?;
            Some(Vec3::from_array(space::to_game(world)))
        };
        m.pose = RidePose {
            bike_origin: Vec3::from_array(space::to_game(tf.translation)),
            rider,
            heading,
            lean: m.pose.lean,
            // Mesh axes are forward/up/right. Include the actual idle roll.
            bike_frame: bike_frame_from_rotation(tf.rotation),
            hang_off: m.ease.hang_off.x,
            weight_shift: m.ease.weight_shift.x,
            pitch: m.suspension.pitch,
            left_ground: m.stop.ground.map(|pt| (pt, m.stop.blend())),
            eye: rider + Vec3::from_array(space::to_game(tf.rotation * Vec3::Y * 49.0)) - Vec3::Z * m.drawn_sink(),
            grips: [mesh.grip_l, mesh.grip_r].map(target),
            pegs: [mesh.peg_l, mesh.peg_r].map(target),
            ..m.pose
        };
        if !view.third_person_view() {
            (player.heading, player.pitch) =
                m.look.update(heading, Vec2::from_array(seat.look), dt);
            m.look_stale = false;
            player.body_eye = Some(m.pose.eye.to_array());
        } else {
            player.heading = heading;
            player.body_eye = None;
            m.look = Look::default();
        }
        seat.hold = Some(player.feet);
        seat.seated = true;
        seat.aloft = m.suspension.airborne();
        seat.speed = m.speed.abs();
        seat.game = true;
        seat.leave = false;
        seat.look = [0.0; 2];
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct Rider<'w, 's> {
    commands: Commands<'w, 's>,
    vehicles: Option<Res<'w, crate::codemod_p2d::Phase2dBridge>>,
    seat: ResMut<'w, PlayerSeat>,
    player: Option<ResMut<'w, Player>>,
    view: ResMut<'w, PlayerControl>,
    phys: Option<ResMut<'w, PhysState>>,
    script: Option<ResMut<'w, ScriptState>>,
    feedback: Option<ResMut<'w, crate::combat::HitFeedback>>,
    sim: Option<ResMut<'w, crate::sim::SimState>>,
    custom: Option<Res<'w, crate::vehicle_custom::VehicleCustomState>>,
    locks: Option<Res<'w, ControlLocks>>,
    fell: Option<ResMut<'w, Messages<Fell>>>,
    ease: Option<ResMut<'w, crate::view_ease::ViewEase>>,
    get_off: Query<'w, 's, &'static RideGetOff>,
    down: Option<Res<'w, crate::coop_downed::DownedScreen>>,
    coop: Option<Res<'w, crate::coop_downed::CoopSeat>>,
    owners: Query<'w, 's, &'static RideOwner>,
}

/// Seconds the view takes from the player on foot to the ride and back.
const SEAT_EASE: f32 = 0.7;

impl Rider<'_, '_> {
    /// The ride camera taking over or handing back is a move, not a cut.
    fn ease_seat(&mut self) {
        if let Some(ease) = self.ease.as_deref_mut() {
            ease.offer(SEAT_EASE);
        }
    }

    fn vehicle_took_seat(&self) -> bool {
        self.vehicles
            .as_deref()
            .is_some_and(|bridge| bridge.holds_player())
    }

    fn player_blocked(&self) -> bool {
        self.locks.as_deref().is_some_and(|l| l.movement) || self.player_fallen()
    }

    fn player_fallen(&self) -> bool {
        self.script
            .as_deref()
            .and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| {
                rt.game.knockout(FormId::PLAYER_REF).is_some()
                    || rt.game.is_dead(FormId::PLAYER_REF)
            })
    }

    fn leave_pillion(&mut self, ride: &mut RideToggle) {
        if ride.host_pillion.is_some() {
            self.ease_seat();
        }
        ride.leave_host_pillion(
            Some(&mut self.seat), self.player.as_deref_mut(), self.phys.as_deref_mut(), self.vehicles.as_deref(),
        );
    }

    fn snap_pillion(&mut self, ride: &mut RideToggle, bikes: &Bikes) -> bool {
        let Some(rear) = &ride.host_pillion else { return false };
        let root = rear.root;
        let Ok((_, mesh, tf, vis)) = bikes.roots.get(root) else { return false };
        if !ride.host_pillion_live() || *vis == Visibility::Hidden
            || bikes.handle_tokens.get(root).map(|t| t.0).ok() != Some(rear.token.get())
            || rear.markers != (mesh.rider, mesh.seat_rear)
            || self.seat.moved_away || self.seat.on.is_some() || self.seat.attached
            // Locked controls keep a rider in the seat, as they do at the bars.
            || self.vehicle_took_seat() || self.player_fallen() || !self.owners.contains(root)
            || !self.coop.as_deref().is_some_and(|seat| seat.host && !seat.guest)
            || self.down.as_deref().is_some_and(|down| down.0.is_some())
            || self.script.as_deref().and_then(|s| s.rt.as_ref())
                .is_some_and(|rt| ride.pillion_driver.is_some_and(|id| rt.game.is_dead(FormId(id))))
        {
            return false;
        }
        let Some(player) = self.player.as_deref_mut() else { return false };
        let Some(front) = bikes.marker(root, mesh.rider, tf) else { return false };
        let back = match mesh.seat_rear {
            Some(node) => {
                let Some(at) = bikes.marker(root, node, tf) else { return false };
                Some(at)
            }
            None => None,
        };
        let at = Vec3::from_array(space::to_game(pillion_world_pos_bevy(tf, front, back)));
        let frame = bike_frame_from_rotation(tf.rotation);
        let forward = frame * Vec3::Y;
        let heading = forward.x.atan2(forward.y).rem_euclid(std::f32::consts::TAU);
        let eye = at + frame * Vec3::Z * 49.0;
        let eye = self.phys.as_deref().map_or(eye, |p| over_ground(p, eye));
        player.heading = ride.local_pillion_pose.map_or(heading, |last| {
            (player.heading + heading - last.heading).rem_euclid(std::f32::consts::TAU)
        });
        if ride.local_pillion_pose.is_none() {
            player.pitch = 0.0;
        }
        player.feet = at.to_array();
        player.body_eye = (!self.view.third_person_view()).then_some(eye.to_array());
        ride.local_pillion_pose = Some(RidePose {
            bike_origin: Vec3::from_array(space::to_game(tf.translation)),
            rider: at, eye, heading, bike_frame: frame, ..default()
        });
        self.seat.hold = Some(player.feet);
        self.seat.seated = true;
        self.seat.game = true;
        self.seat.leave = false;
        self.seat.look = [0.0; 2];
        self.seat.speed = ride.remote_forward_speed(root).unwrap_or_default().abs();
        self.seat.aloft = ride.parked.get(&root).is_some_and(Suspension::airborne);
        if let Some(c) = self.phys.as_deref_mut().and_then(|p| p.player.as_mut()) {
            c.carrier = ride.chassis_ref(root).map(fnv_phys::Key::Ref);
        }
        true
    }

    fn dismount(&mut self, ride: &mut RideToggle) {
        let Some(m) = ride.mounted.take() else { return };
        if let Some(feedback) = self.feedback.as_deref_mut() {
            feedback.on_bike = false;
            feedback.ride_knocks.clear();
        }
        let (root, yaw, lean) = (m.root, m.yaw, m.shown_lean());
        let side = self.get_off.get(root).map_or(GET_OFF_SIDE, |g| g.0);
        self.ease_seat();
        ride.parked.insert(
            root,
            Suspension {
                wheelbase_m: m.suspension.wheelbase_m,
                pitch: m.suspension.pitch,
                grade: m.suspension.grade,
                vz: m.suspension.vz,
                // The bike stays as it was left and goes over onto its stand from there.
                stand_lean: lean,
                settle: Some(Settle::new(lean)),
                bars: m
                    .steering
                    .map(|(node, rest)| (node, rest * Quat::from_rotation_y(m.bar_angle), rest)),
                ..default()
            },
        );
        self.commands.queue(move |world: &mut World| {
            if let Some(mut tf) = world.get_mut::<Transform>(root) {
                tf.rotation = bike_rotation(yaw, m.suspension.pitch, lean);
            }
        });
        for (node, rest) in m.wheels.into_iter().flatten() {
            self.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(node) {
                    *tf = rest;
                }
            });
        }
        static ON: std::sync::Once = std::sync::Once::new();
        ON.call_once(|| info!("mod ride: dismount on"));
        if let Some(c) = self.phys.as_deref_mut().and_then(|p| p.player.as_mut()) {
            c.carrier = None;
        }
        self.view.pov = m.previous_view;
        self.view.weapon_out = m.previous_weapon;
        if let Some(player) = self.player.as_deref_mut() {
            player.body_eye = None;
            if !self.seat.moved_away && self.seat.hold.is_some() && self.seat.on.is_none() {
                player.pitch = m.previous_pitch;
            }
        }
        if self.seat.on.is_some() {
            return;
        }
        self.seat.game = false;
        if self.vehicle_took_seat() {
            return;
        }
        // The bike's own state goes with it, however the player leaves.
        (self.seat.aloft, self.seat.speed) = (false, 0.0);
        // Travel already chose a new position. Never return to the old world.
        if self.seat.hold.take().is_none() || self.seat.moved_away {
            self.seat.seated = false;
            return;
        }
        self.seat.seated = false;
        self.seat.leave = false;
        self.seat.look = [0.0; 2];
        if let (Some(phys), Some(player)) = (self.phys.as_deref_mut(), self.player.as_deref_mut()) {
            // Phase 2D mirrors the local X exit. Rotate its frame to try both bike sides.
            let rot = Quat::from_rotation_z(m.yaw - FRAC_PI_2);
            let spot = find_safe_dismount_spot(
                phys,
                m.pos.to_array(),
                rot.to_array(),
                [-side, 0.0, 24.0],
            );
            place_dismounted_player(phys, player, spot);
        }
    }
}

/// Never place a passenger from the previous world beside the old bike.
pub(crate) fn forget_host_pillion(world: &mut World) {
    if world.get_resource::<RideToggle>().is_none_or(|r| r.host_pillion.is_none()) {
        return;
    }
    let bridge = world.get_resource::<crate::codemod_p2d::Phase2dBridge>().cloned();
    world.resource_scope(|world, mut ride: Mut<RideToggle>| {
        let seat = world.get_resource_mut::<PlayerSeat>().map(Mut::into_inner);
        ride.leave_host_pillion(seat, None, None, bridge.as_ref());
    });
    if let Some(mut player) = world.get_resource_mut::<Player>() {
        player.body_eye = None;
    }
    if let Some(c) = world.get_resource_mut::<PhysState>().and_then(|p| p.into_inner().player.as_mut()) {
        c.carrier = None;
    }
}

fn release(mut ride: ResMut<RideToggle>, mut rider: Rider) {
    rider.leave_pillion(&mut ride);
    rider.dismount(&mut ride);
    ride.pending_crash = None;
    ride.crash_monitor = None;
    for (&root, suspension) in ride.parked.iter_mut() {
        if suspension.settle.take().is_none() {
            continue;
        }
        let bars = suspension.bars.take();
        let wheels = std::mem::take(&mut suspension.wheels);
        rider.commands.queue(move |world: &mut World| {
            if let Some(mut tf) = world.get_mut::<Transform>(root) {
                let forward = tf.rotation * Vec3::X;
                let (yaw, pitch) = ((-forward.z).atan2(forward.x), forward.y.clamp(-1.0, 1.0).asin());
                tf.rotation = bike_rotation(yaw, pitch, 0.0);
            }
            if let Some((node, _, rest)) = bars {
                if let Some(mut tf) = world.get_mut::<Transform>(node) {
                    tf.rotation = rest;
                }
            }
            for (node, rest) in wheels.into_iter().flatten() {
                if let Some(mut tf) = world.get_mut::<Transform>(node) {
                    *tf = rest;
                }
            }
        });
    }
    for (root, bike) in ride.downed.drain() {
        let upright = bike_rotation(bike.yaw, bike.suspension.pitch, 0.0);
        rider.commands.queue(move |world: &mut World| {
            if let Some(mut tf) = world.get_mut::<Transform>(root) {
                tf.rotation = upright;
            }
        });
        for (node, rest) in bike.wheels.into_iter().flatten() {
            rider.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(node) {
                    *tf = rest;
                }
            });
        }
        if let Some((node, rest)) = bike.steering {
            rider.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(node) {
                    tf.rotation = rest;
                }
            });
        }
    }
    if let Some(p) = rider.phys.as_deref_mut() {
        for (_, id) in ride.chassis.drain() {
            if p.world.ref_object_keyframed(id, 0) {
                p.world.remove_ref(id);
            }
        }
    } else {
        ride.chassis.clear()
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DoorPlacement<'w, 's> {
    pub seat: Option<ResMut<'w, PlayerSeat>>,
    pub(crate) corner: Option<ResMut<'w, crate::corner_messages::CornerMessages>>,
    ride: Option<ResMut<'w, RideToggle>>,
    view: Option<ResMut<'w, PlayerControl>>,
    roots: ParamSet<'w, 's, (Bikes<'w, 's>, Query<'w, 's, &'static mut Transform, With<RideMesh>>)>,
}

impl DoorPlacement<'_, '_> {
    pub(crate) fn gate_current(&mut self, seats: BikeSeats, token: HandleToken) -> bool {
        let Some(ride) = self.ride.as_deref() else { return false };
        if ride.gate_seats(seats.root) != Some(seats) { return false }
        self.roots.p0().gate_ride(ride, seats.root, true).is_some_and(|r| r.token == token)
    }

    pub(crate) fn put_driver(
        &mut self,
        root: Entity,
        pos: [f32; 3],
        rot: [f32; 4],
        seat: (u8, u32),
        door: u32,
        world: u32,
    ) {
        let basis = Quat::from_rotation_x(FRAC_PI_2);
        let rotation = (basis.inverse() * Quat::from_array(rot) * basis).normalize();
        let mut roots = self.roots.p1();
        // gate_current validated this exact root with no intervening world mutation.
        let mut tf = roots.get_mut(root).expect("live gate bike");
        tf.translation = space::to_bevy(pos);
        tf.rotation = rotation;
        let ride = self.ride.as_deref_mut().expect("live gate driver");
        ride.turn_remote_at_gate(root, rotation, seat, door, world);
        ride.driver_feet.remove(&root);
        if let Some(rear) = ride.host_pillion.as_mut().filter(|r| r.root == root) {
            rear.chase = default();
        }
    }

    pub(crate) fn align_bike(&mut self, root: Entity, pos: [f32; 3], feet: [f32; 3], rot: [f32; 4]) {
        let Some(ride) = self.ride.as_deref_mut().filter(|r| r.local_pillion == Some(root)) else { return };
        let basis = Quat::from_rotation_x(FRAC_PI_2);
        let rotation = (basis.inverse() * Quat::from_array(rot) * basis).normalize();
        if let Some(pose) = ride.local_pillion_pose.as_mut() {
            let frame = bike_frame_from_rotation(rotation);
            let turn = frame * pose.bike_frame.inverse();
            let origin = Vec3::from_array(pos);
            for point in pose.grips.iter_mut().chain(&mut pose.pegs).flatten() {
                *point = origin + turn * (*point - pose.bike_origin);
            }
            pose.left_ground = None;
            pose.bike_origin = origin;
            pose.bike_frame = frame;
            let (yaw, pitch, lean) = bike_angles(rotation);
            pose.pitch = pitch;
            pose.lean = lean;
            pose.heading = FRAC_PI_2 - yaw;
            pose.rider = Vec3::from_array(feet);
            pose.eye = pose.rider + pose.bike_frame * Vec3::Z * 49.;
        }
        ride.guest_foot = default();
        ride.guest_wheels = default();
        ride.guest_height = None;
        ride.guest_fall = None;
    }

    pub(crate) fn place(
        &mut self,
        root: Entity,
        pos: [f32; 3],
        rot: [f32; 4],
        player: &mut Player,
    ) -> bool {
        let Some(seat) = self.seat.as_deref_mut() else { return false };
        let (Some(ride), Some(view)) = (self.ride.as_deref_mut(), self.view.as_deref_mut()) else {
            return false;
        };
        if ride.mounted_root() != Some(root) && ride.local_pillion_root() != Some(root) {
            return false;
        }
        let forward = Quat::from_array(rot) * Vec3::X;
        let yaw = forward.y.atan2(forward.x);
        {
            let mut roots = self.roots.p1();
            let Ok(mut tf) = roots.get_mut(root) else { return false };
            tf.translation = space::to_bevy(pos);
            tf.rotation = if ride.local_pillion == Some(root) {
                let basis = Quat::from_rotation_x(FRAC_PI_2);
                (basis.inverse() * Quat::from_array(rot) * basis).normalize()
            } else {
                Quat::from_rotation_y(yaw)
            };
        }
        seat.moved_away = false;
        if let Some(m) = ride.mounted.as_mut() {
            m.pos = Vec3::from_array(pos);
            m.yaw = yaw;
            m.speed = 0.;
            m.controls = default();
            m.suspension = Suspension {
                wheelbase_m: m.suspension.wheelbase_m,
                comp: SAG,
                ..default()
            };
            m.bank = default();
            m.wobble = default();
            m.slip = 0.;
            m.throttle_cut = 0.;
            m.contact = None;
            m.sweep = Sweep::Idle;
            m.stop = default();
            m.assist = default();
            m.angle = 0.;
            m.bar_angle = 0.;
            m.bar_rate = 0.;
            m.wheel_speed = [0.; 2];
            m.yaw_rate = 0.;
            m.pitch_rate = 0.;
            m.flight_yaw = None;
            m.air_start_pitch = 0.;
            m.air_flips = 0;
            m.air_elapsed = 0.;
            m.air_yaw_rate = 0.;
            m.fp_air_pitch = 0.;
            m.fp_tip = 0.;
            m.fp_tip_limit = 0.;
            m.fp_air_limit = 0.;
            (m.fp_flown, m.fp_landing) = (None, None);
            m.motion = default();
            (m.give, m.give_before) = (default(), 0.0);
            m.look = default();
            m.ease = default();
            m.pose = default();
            // Retain the selected POV and orbit, discard source-world camera smoothing.
            m.chase = m.chase.as_ref().map(|_| Chase { yaw, ..default() });
            self.roots.p0().snap(m, 0., seat, player, view);
        }
        // The network seat and its world-space grip targets are turned together
        // by align_bike once the authoritative rider position is known.
        true
    }
}

/// Upside down at a landing the rider's eye is under the ground: it is kept this far over
/// the terrain.
const EYE_CLEARANCE: f32 = 12.0;

fn over_ground(phys: &PhysState, eye: Vec3) -> Vec3 {
    phys.terrain_z(eye.x, eye.y).map_or(eye, |ground| eye.with_z(eye.z.max(ground + EYE_CLEARANCE)))
}

fn sync_seat(
    mut ride: ResMut<RideToggle>,
    bikes: Bikes,
    mut rider: Rider,
    time: Option<Res<Time>>,
) {
    if ride.host_pillion.as_ref().is_some_and(|rear| rear.thrown) {
        return;
    }
    if ride.host_pillion_root().is_some_and(|root| rider.vehicles.as_deref()
        .is_some_and(|b| b.bike_crossing(root))) { return; }
    if ride.host_pillion.is_some() {
        if rider.seat.hold.is_none() || !rider.snap_pillion(&mut ride, &bikes) {
            rider.leave_pillion(&mut ride);
        }
        return;
    }
    let Some(m) = &mut ride.mounted else { return };
    if rider.vehicles.as_deref().is_some_and(|b| b.ride_in_transit()) {
        return;
    }
    if rider.seat.hold.is_none()
        || rider.seat.on.is_some()
        || rider.vehicle_took_seat()
        || rider.seat.moved_away
        || rider.player.is_none()
        || !bikes
            .roots
            .get(m.root)
            .is_ok_and(|(_, _, _, v)| *v != Visibility::Hidden)
    {
        rider.dismount(&mut ride);
    } else if let Some(player) = rider.player.as_deref_mut() {
        bikes.snap(
            m,
            time.map_or(0.0, |t| t.delta_secs()),
            &mut rider.seat,
            player,
            &mut rider.view,
        );
        if let Some(phys) = rider.phys.as_deref() {
            m.pose.eye = over_ground(phys, m.pose.eye);
            player.body_eye = player.body_eye.map(|e| over_ground(phys, Vec3::from_array(e)).to_array());
        }
    }
}

fn activate(
    input: ControlInput,
    mut ride: ResMut<RideToggle>,
    bikes: Bikes,
    mut rider: Rider,
    mut target: ResMut<Target>,
    time: Option<Res<Time>>,
) -> bool {
    ride.aimed = None;
    if let Some(bridge) = rider.vehicles.as_deref().filter(|b| b.uses_held()).cloned() {
        let seated = ride.mounted_root().or(ride.local_pillion)
            .and_then(|root| bikes.handle_tokens.get(root).ok())
            .map(|t| t.0);
        let mut places: std::collections::BTreeMap<u64, _> = bikes.roots.iter()
            .filter(|(_, _, _, vis)| **vis != Visibility::Hidden)
            .filter_map(|(root, mesh, tf, _)| Some((bikes.handle_tokens.get(root).ok()?.0, bikes.place(root, mesh, tf))))
            .collect();
        bridge.place_uses(|token| places.remove(&token));
        if let Some((token, seat)) = bridge.step_uses(time.map_or(0.0, |t| t.delta_secs()), seated) {
            let outcome = seat_for_mod(&input, &mut ride, &bikes, &mut rider, token, seat);
            info!("mod ride: seat player token={} seat={seat:?}: {outcome:?}", token.get());
            bridge.answer_use(token, outcome);
            if outcome != UseState::Refused {
                return true;
            }
        }
    }
    let bridge = rider.vehicles.as_deref();
    // A gate owns the tap. Its hold threshold supplies one press, then the stop
    // must keep advancing even while the gate still owns Activate.
    let reserved = bridge.is_some_and(|b| b.reserve_activate());
    let pressed = if reserved {
        bridge.is_some_and(|b| b.ride_dismount())
    } else {
        input.just_pressed(Control::Activate)
    };
    if let Some(pillion_root) = ride.local_pillion {
        // Behind somebody there is no brake to pull, and nobody steps off at speed.
        if ride.riding_pillion() && (rider.seat.aloft || rider.seat.speed > STEP_OFF_SPEED) {
            return pressed;
        }
        if ride.host_pillion.is_some() {
            if pressed {
                rider.leave_pillion(&mut ride);
            }
            return pressed;
        }
        let rolls = ride.guest_driver_speed.is_some_and(|kmh| kmh.abs() / 3.6 * UNITS_PER_M > LEAVE_SPEED);
        if !ride.gets_off(pressed, rolls) {
            return pressed;
        }
        ride.guest_bike_toggle = Some(pillion_root);
        return true;
    }
    if let Some(m) = ride.mounted.as_ref() {
        let rolls = m.speed.abs() > LEAVE_SPEED;
        if !ride.gets_off(pressed, rolls) {
            return pressed;
        }
        rider.dismount(&mut ride);
        return true;
    }
    if ride.leaving {
        ride.leaving = false;
    }
    if reserved || input.grey_prompt_up() || rider.vehicle_took_seat()
        || rider.seat.hold.is_some()
        || rider.seat.on.is_some()
        || rider.seat.moved_away
        || rider.player_blocked()
    {
        return false;
    }
    let (Some(player), Some(phys)) = (rider.player.as_deref_mut(), rider.phys.as_deref_mut())
    else {
        return false;
    };
    let picked = bikes.pick(player, &rider.view, &target, &ride, phys).or_else(|| {
        let other = target.0.as_ref().filter(|t| !ride.chassis.values().any(|id| *id == t.form_id));
        bikes.underfoot(player, &ride).filter(|(root, _)| other.is_none_or(|t| ride.seat_left_beside(t.form_id) == Some(*root)))
    }).or_else(|| {
        let third = rider.view.pov == crate::control::Pov::Third;
        if !(third || ride.coop_guest) || target.0.is_some() {
            return None;
        }
        bikes.nearby_bike(player, &ride, phys, rider.vehicles.as_deref())
    });
    let Some((root, distance)) = picked else {
        return false;
    };
    let set_prompt = rider.vehicles.as_deref().zip(bikes.handle_tokens.get(root).ok())
        .and_then(|(bridge, token)| bridge.ride_prompt(token.0));
    if set_prompt == Some(fnv_codemod::phase2d::VehicleUsePrompt::None) {
        return false;
    }
    ride.aimed = Some(root);
    if !pressed {
        let steal_decision = entry_decision(&bikes, &rider, root);
        // find_target refreshes the native pick each frame before this system.
        // A newly spawned mesh may not have a chassis until the first physics tick.
        let is_crime = matches!(steal_decision, crate::vehicle_custom::StealDecision::Steal { .. });
        let action_label = if is_crime {
            "Steal"
        } else if let Some(fnv_codemod::phase2d::VehicleUsePrompt::Label(text)) = &set_prompt {
            text.as_str()
        } else if ride.coop_guest {
            if ride.pillion(root).is_some() { "Ride" } else { "Ride / Pillion" }
        } else {
            "Ride"
        };
        target.0 = Some(Targeted {
            form_id: ride.chassis.get(&root).copied().unwrap_or_default(),
            name: bikes
                .roots
                .get(root)
                .ok()
                .and_then(|(_, m, _, _)| m.display_name.clone())
                .unwrap_or_else(|| "Motorcycle".into()),
            action: Action::Custom(action_label.into()),
            distance,
            source: pick::Source::Bounds,
            crime: is_crime,
            empty: false,
            through: None,
        });
        return false;
    }
    if let (Some(bridge), Ok(token)) = (rider.vehicles.as_deref(), bikes.handle_tokens.get(root)) {
        if bridge.press_use(token.0) {
            return true;
        }
    }
    if ride.coop_guest {
        info!("mod ride: guest enter request root={root:?} distance={distance:.1}");
        ride.guest_bike_toggle = Some(root);
        return true;
    }
    take_bike(&mut ride, &bikes, &mut rider, root, RideControls::read(&input))
}

fn entry_decision(bikes: &Bikes, rider: &Rider, root: Entity) -> crate::vehicle_custom::StealDecision {
    let owner = rider
        .custom
        .as_deref()
        .and_then(|cs| {
            bikes
                .handle_tokens
                .get(root)
                .ok()
                .and_then(|t| cs.get_by_token(t.0))
                .or_else(|| cs.get_by_key("moto-bike"))
                .map(|r| r.owner)
        })
        .unwrap_or(crate::vehicle_custom::VehicleOwner::None);
    crate::vehicle_custom::decide_vehicle_entry(owner, None, true)
}

/// Seats the local player on the mod's ride `token`, as Activate on it would.
fn seat_for_mod(
    input: &ControlInput,
    ride: &mut RideToggle,
    bikes: &Bikes,
    rider: &mut Rider,
    token: HandleToken,
    seat: Option<u8>,
) -> UseState {
    let Some((root, mesh, at, _)) = bikes.roots.iter().find(|&(root, _, _, vis)| {
        *vis != Visibility::Hidden && bikes.handle_tokens.get(root).is_ok_and(|t| t.0 == token.get())
    }) else {
        return UseState::Refused;
    };
    let near = rider.player.as_deref().is_some_and(|player| {
        at.translation.distance(space::to_bevy(player.feet)) <= SEAT_REACH
    });
    if !near
        || ride.mounted.is_some()
        || ride.local_pillion.is_some()
        || rider.vehicle_took_seat()
        || rider.seat.hold.is_some()
        || rider.seat.on.is_some()
        || rider.seat.moved_away
        || rider.player_blocked()
    {
        return UseState::Refused;
    }
    if ride.coop_guest {
        // The host gives the seat. The rear one is the only one this side knows to be taken.
        if seat == Some(1) && ride.pillion(root).is_some() {
            return UseState::Refused;
        }
        ride.guest_bike_toggle = Some(root);
        return UseState::Asked;
    }
    if seat == Some(1) {
        let Some(driver) = ride.remote_bikes.get(&root) else { return UseState::Refused };
        if driver.pillion_token != Some(token.get()) || ride.pillion(root).is_some()
            || rider.phys.is_none() || driver.stand.as_ref().is_some_and(Settle::lying)
        {
            return UseState::Refused;
        }
        let (actor, driver_generation) = (driver.actor, driver.generation);
        ride.host_pillion = Some(HostPillion {
            root, token, driver_generation, markers: (mesh.rider, mesh.seat_rear), chase: default(),
            thrown: false,
        });
        ride.set_pillion(root, Some(FormId::PLAYER_REF.0));
        ride.set_local_pillion(Some(root), None);
        ride.set_pillion_driver(Some(actor));
        if !rider.snap_pillion(ride, bikes) {
            rider.leave_pillion(ride);
            return UseState::Refused;
        }
        rider.ease_seat();
        return UseState::Seated;
    }
    if seat.unwrap_or(0) != 0 || !take_bike(ride, bikes, rider, root, RideControls::read(input)) {
        return UseState::Refused;
    }
    UseState::Seated
}

fn take_bike(
    ride: &mut RideToggle,
    bikes: &Bikes,
    rider: &mut Rider,
    root: Entity,
    controls: RideControls,
) -> bool {
    let steal_decision = entry_decision(bikes, rider, root);
    let mounted = mount(ride, bikes, rider, root, controls);
    if mounted {
        if let crate::vehicle_custom::StealDecision::Steal { victim } = steal_decision {
            let witnesses = if let Some(rt) = rider.script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                if let Some(sim) = rider.sim.as_deref_mut() {
                    crate::script::with_world(rt, sim, |rt| {
                        rt.game.player_stole_from_owner(FormId(victim), "Motorcycle")
                    })
                } else {
                    rt.game.player_stole_from_owner(FormId(victim), "Motorcycle")
                }
            } else {
                0
            };
            info!(
                "vehicle: steal vehicle=motorcycle owner=0x{:08X} witnesses={}",
                victim, witnesses
            );
        }
    }
    mounted
}

fn mount(
    ride: &mut RideToggle,
    bikes: &Bikes,
    rider: &mut Rider,
    root: Entity,
    controls: RideControls,
) -> bool {
    if ride.mounted.is_some()
        || ride.remote_bikes.contains_key(&root)
        || rider.vehicle_took_seat()
        || rider.seat.hold.is_some()
        || rider.seat.on.is_some()
        || rider.seat.moved_away
        || rider.player_blocked()
        || rider.phys.is_none()
    {
        return false;
    }
    let Some(player) = rider.player.as_deref_mut() else {
        return false;
    };
    let Ok((_, mesh, tf, _)) = bikes.roots.get(root) else {
        return false;
    };
    let downed = ride.downed.remove(&root);
    ride.lying.remove(&root);
    ride.crash_monitor = None;
    let (yaw, pitch, lies) = bike_angles(tf.rotation);
    let upright = bike_rotation(yaw, pitch, 0.0);
    let upright_tf = Transform {
        rotation: upright,
        ..*tf
    };
    // A parked bike goes over from its stand to the rider's lean, not by way of upright.
    let parked = downed.is_none().then(|| ride.parked.get(&root)).flatten();
    let rise = rider.vehicles.as_deref().zip(bikes.handle_tokens.get(root).ok())
        .and_then(|(bridge, token)| bridge.ride_rise(token.0))
        .filter(|_| lies.abs() > LYING_LEAN);
    let stand = if let Some(rise) = rise {
        info!("mod ride: standing the bike up from {:.0} degrees", lies.to_degrees());
        Some(Settle::rising(lies, rise))
    } else {
        parked.filter(|s| s.stand_lean != 0.0).map(|s| Settle::new(s.stand_lean))
    };
    // The rider starts on the bike as it lies; from its stand, on the bike upright.
    let seat_tf = if stand.as_ref().is_some_and(Settle::lying) { *tf } else { upright_tf };
    let bars_rest = parked.and_then(|s| s.bars).map(|(node, _, rest)| (node, rest));
    let wheels_rest = parked.map(|s| s.wheels).unwrap_or_default();
    let shown = bike_rotation(yaw, pitch, stand.as_ref().map_or(0.0, |s| s.from));
    rider.commands.queue(move |world: &mut World| {
        if let Some(mut tf) = world.get_mut::<Transform>(root) {
            tf.rotation = shown;
        }
    });
    let steering = downed.as_ref().map(|d| d.steering).unwrap_or_else(|| {
        bars_rest.or_else(|| {
            mesh.steer
                .and_then(|node| Some((node, bikes.nodes.get(node).ok()?.0.rotation)))
        })
    });
    let wheels = downed.as_ref().map(|d| d.wheels).unwrap_or_else(|| {
        let nodes = [mesh.wheel_f, mesh.wheel_r];
        std::array::from_fn(|i| {
            let node = nodes[i]?;
            wheels_rest[i].or_else(|| Some((node, *bikes.nodes.get(node).ok()?.0)))
        })
    });
    let surface = bikes.sample_surface(root, mesh, &upright_tf);
    let wheelbase_m = bikes.wheelbase_m(root, mesh, &upright_tf);
    let parts = [
        (wheels[0].map(|w| w.0), "bike_wheel_f"),
        (wheels[1].map(|w| w.0), "bike_wheel_r"),
        (steering.map(|s| s.0), "bike_steer"),
    ];
    for (node, name) in parts {
        let Some((node, tf)) = node.and_then(|node| bikes.nodes.get(node).ok().map(|found| (node, *found.0))) else { continue };
        rider.commands.entity(node).try_insert_if_new((BikePart(name), DrawnSteps { prev: tf, cur: tf, shown: tf }));
    }
    ride.driver_generation = ride.new_generation();
    // Combat and Activate both run between fixed steps. The new
    // reservation must never inherit a previous rider's queue.
    if let Some(feedback) = rider.feedback.as_deref_mut() {
        feedback.ride_knocks.clear();
        feedback.on_bike = true;
    }
    ride.landing_fall = 0.0;
    let m = ride.mounted.insert(Mount {
        before_step: None,
        draw_alpha: None,
        draw_lean: None,
        draw_shift: Vec3::ZERO,
        stand,
        view_bridge: rider.vehicles.as_deref().cloned(),
        bank: default(),
        slip: 0.0,
        slide: Slide::default(),
        burnout: Burnout::default(),
        throttle_cut: 0.0,
        contact: None,
        sweep: Sweep::Idle,
        stop: default(),
        pose: default(),
        ease: default(),
        surface,
        motion: default(),
        look: default(),
        chase: None,
        steering,
        previous_pitch: player.pitch,
        look_stale: false,
        previous_weapon: rider.view.weapon_out,
        angle: 0.0,
        bar_angle: 0.0,
        bar_rate: 0.0,
        wheels,
        assist: default(),
        flight_yaw: None,
        air_start_pitch: pitch,
        air_flips: 0,
        air_elapsed: 0.0,
        air_yaw_rate: 0.0,
        fp_air_pitch: 0.0,
        fp_hill: 0.0,
        fp_tip: 0.0,
        fp_tip_limit: 0.0,
        fp_air_limit: 0.0,
        fp_flown: None,
        fp_landing: None,
        bounce: 0.0,
        bounce_left: 0.0,
        give: default(),
        give_before: 0.0,
        suspension: ride.parked.remove(&root).unwrap_or(Suspension {
            wheelbase_m,
            pitch,
            grade: pitch,
            ..default()
        }),
        contacts: default(),
        wheel_spin: [0.0; 2],
        wheel_speed: [0.0; 2],
        stunt_log_timer: 1.0,
        wobble: default(),
        yaw_rate: 0.0,
        pitch_rate: 0.0,
        root,
        previous_view: rider.view.pov,
        controls,
        speed: 0.0,
        pos: Vec3::from_array(space::to_game(tf.translation)),
        yaw,
    });
    if let Some(c) = rider.phys.as_deref_mut().and_then(|p| p.player.as_mut()) {
        c.carrier = ride.chassis.get(&root).copied().map(fnv_phys::Key::Ref);
    }
    rider.view.weapon_out = false;
    rider.view.drop_aim();
    rider.view.trigger = false;
    rider.view.reload = false;
    rider.view.orbit = default();
    // Spelt out: `player` still borrows the rider.
    if let Some(ease) = rider.ease.as_deref_mut() {
        ease.offer(SEAT_EASE);
    }
    bikes.snap_with(m, 0.0, &seat_tf, &mut rider.seat, player, &mut rider.view);
    true
}

// [design] A mod seats the player from where Activate reaches: its reach plus half a bike.
const SEAT_REACH: f32 = pick::REACH + HALF[0];

// [design] The console can reach a bike within five metres without aiming.
const MOUNT_RANGE: f32 = 350.0;

const LAUNCH_USAGE: &str = "bike launch <speed> <up> [player]";

pub(crate) fn console_reply(world: &mut World, args: String) -> String {
    world
        .run_system_cached_with(bike_command, args)
        .unwrap_or_else(|err| format!("bike unavailable: {err:?}"))
}

fn bike_command(
    In(line): In<String>,
    mut ride: ResMut<RideToggle>,
    bikes: Bikes,
    mut rider: Rider,
    players: Option<Res<crate::codemod_p4b::Phase4bBridge>>,
) -> String {
    static ON: std::sync::Once = std::sync::Once::new();
    ON.call_once(|| info!("mod ride: console on"));
    let nearest = |player: &Player| {
        let feet = space::to_bevy(player.feet);
        bikes
            .roots
            .iter()
            .filter(|(_, _, _, v)| **v != Visibility::Hidden)
            .map(|(e, _, tf, _)| (e, tf.translation.distance(feet)))
            .filter(|(_, d)| *d <= MOUNT_RANGE)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(e, _)| e)
    };
    let line = line.to_ascii_lowercase();
    let args: Vec<_> = line.split_whitespace().collect();
    match args.as_slice() {
        ["cam", yaw] | ["cam", yaw, _] => {
            let usage = "bike cam <yaw_deg> [dist_m]";
            let (Ok(yaw), Ok(distance)) = (
                yaw.parse::<f32>(),
                args.get(2).copied().unwrap_or("3.5").parse::<f32>(),
            ) else {
                return usage.into();
            };
            let units = distance * 70.0;
            if !yaw.is_finite() || !units.is_finite() || units <= 0.0 {
                return usage.into();
            }
            if yaw == 0.0 {
                ride.orbit = None;
                return "bike: chase camera reset".into();
            }
            ride.orbit = Some(((yaw % 360.0).to_radians(), units));
            format!("bike: chase offset {yaw} deg, distance {distance} m")
        }
        ["mount"] => {
            if ride.mounted.is_some() {
                return "bike: already mounted".into();
            }
            let Some(root) = rider.player.as_deref().and_then(nearest) else {
                return "bike: no ride within 5 m".into();
            };
            if !mount(&mut ride, &bikes, &mut rider, root, default()) {
                return "bike: seat or player unavailable".into();
            }
            ride.enabled = true;
            ride.explicitly_disabled = false;
            rider.commands.queue(|world: &mut World| {
                let _ = world.run_system_cached(sync_chassis);
            });
            "bike: mounted".into()
        }
        ["dismount"] => {
            if ride.mounted.is_none() {
                return "bike: not mounted".into();
            }
            rider.dismount(&mut ride);
            "bike: dismounted".into()
        }
        ["launch", speed, up] => {
            let (Ok(speed), Ok(up)) = (speed.parse::<f32>(), up.parse::<f32>()) else {
                return LAUNCH_USAGE.into();
            };
            if !speed.is_finite() || !up.is_finite() || up <= 0.0 {
                return LAUNCH_USAGE.into();
            }
            let Some(m) = ride.mounted.as_mut() else {
                return "bike: not mounted".into();
            };
            m.speed = speed;
            m.suspension.vz = up;
            m.pos.z += m.suspension.sag(0).max(m.suspension.sag(1)) + 2.0;
            m.suspension.comp = [0.0; 2];
            m.suspension.pitch_mode = PitchMode::Grounded;
            m.suspension.peak_rel_pitch = 0.0;
            m.flight_yaw = Some(m.yaw);
            m.air_start_pitch = m.suspension.pitch;
            m.air_flips = 0;
            m.air_yaw_rate = 0.0;
            m.stunt_log_timer = 1.0;
            let root = m.root;
            let pos = m.pos;
            let yaw = m.yaw;
            let pitch = m.suspension.pitch;
            let lean = m.pose.lean;
            rider.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(root) {
                    tf.translation = space::to_bevy(pos.to_array());
                    tf.rotation = bike_rotation(yaw, pitch, lean);
                }
            });
            format!("bike: launched speed={speed:.1} u/s up={up:.1} u/s")
        }
        // Test aid: another player's bike, on the host, by the player's number (1 for the first
        // guest).
        ["launch", speed, up, player] => {
            let (Ok(speed), Ok(up), Ok(player)) = (speed.parse::<f32>(), up.parse::<f32>(), player.parse::<u8>()) else {
                return LAUNCH_USAGE.into();
            };
            if !speed.is_finite() || !up.is_finite() || up <= 0.0 {
                return LAUNCH_USAGE.into();
            }
            let actor = players.as_deref().and_then(|p| fnv_codemod::phase4b::Phase4bHost::player_actor(p, player));
            let Some((root, lift)) = actor.and_then(|actor| ride.launch_remote(actor, speed, up)) else {
                return format!("bike: player {player} drives no bike that this game moves");
            };
            rider.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(root) {
                    tf.translation.y += lift;
                }
            });
            format!("bike: launched player {player} speed={speed:.1} u/s up={up:.1} u/s")
        }
        ["launch", ..] => LAUNCH_USAGE.into(),
        ["wheelie"] => {
            let Some(m) = ride.mounted.as_mut() else {
                return "bike: not mounted".into();
            };
            let target = m.suspension.grade + CONSOLE_WHEELIE_DEG.to_radians();
            m.suspension.force_wheelie(&mut m.pos.z, target);
            m.pose.pitch = m.suspension.pitch;
            info!("mod ride: wheelie pitch={:.1} balance={:.1} (console)",
                m.suspension.rel_pitch().to_degrees(),
                m.suspension.wheelie_balance(m.controls.weight_shift).to_degrees());
            m.stunt_log_timer = 0.0;
            let root = m.root;
            let pos = m.pos;
            let yaw = m.yaw;
            let pitch = m.suspension.pitch;
            let lean = m.pose.lean;
            rider.commands.queue(move |world: &mut World| {
                if let Some(mut tf) = world.get_mut::<Transform>(root) {
                    tf.translation = space::to_bevy(pos.to_array());
                    tf.rotation = bike_rotation(yaw, pitch, lean);
                }
            });
            format!("bike: wheelie pitch={CONSOLE_WHEELIE_DEG:.1} deg")
        }
        ["crash"] => {
            let Some(m) = ride.mounted.as_ref() else {
                return "bike: not mounted".into();
            };
            let pre_yaw = m.yaw;
            let pre_speed = m.speed;
            let pre_linvel = bike_horizontal_velocity(m.yaw, m.slip, m.speed, m.flight_yaw)
                + Vec3::Z * m.suspension.vz;
            let pre_angvel =
                bike_angular_velocity(m.yaw, m.yaw_rate, m.bank.velocity, m.pitch_rate);
            let start_lean = m.pose.lean + m.wobble.lean();
            let lost = pre_linvel.length();
            if let Some((node, rest)) = crash_mounted(
                &mut ride,
                &mut rider.seat,
                rider.player.as_deref_mut(),
                rider.phys.as_deref_mut(),
                rider.script.as_deref_mut(),
                rider.fell.as_deref_mut(),
                CrashSnapshot {
                    yaw: pre_yaw,
                    speed: pre_speed,
                    linvel: pre_linvel,
                    angvel: pre_angvel,
                    start_lean,
                    lost,
                    hurts: lost,
                    kind: CrashKind::Impact,
                },
            ) {
                rider.commands.queue(move |world: &mut World| {
                    if let Some(mut tf) = world.get_mut::<Transform>(node) {
                        tf.rotation = rest;
                    }
                });
            }
            format!("bike: crashed at {lost:.1} u/s")
        }
        [kind @ ("hit" | "blast"), dx, dy, force] => {
            let usage = "bike hit|blast <dx> <dy> <force>";
            let (Ok(dx), Ok(dy), Ok(force)) =
                (dx.parse::<f32>(), dy.parse::<f32>(), force.parse::<f32>())
            else {
                return usage.into();
            };
            if !dx.is_finite() || !dy.is_finite() || !force.is_finite() || force < 0.0 {
                return usage.into();
            }
            if ride.mounted.is_none() {
                return "bike: not mounted".into();
            }
            let knock = console_knock(*kind == "blast", dx, dy, force);
            if knock_mounted(&mut ride, &mut rider, knock) {
                format!("bike: knocked off by {} force={force:.1}", knock.kind.name())
            } else {
                format!("bike: {} force={force:.1} too weak, still mounted", knock.kind.name())
            }
        }
        [kind @ ("hit" | "blast"), ..] => format!("bike {kind} <dx> <dy> <force>"),
        ["speed"] => {
            let top = ride.speed_limit.unwrap_or(DEFAULT_TOP_SPEED);
            let (low, high) = (TURN_LOW.to_degrees(), TURN_HIGH.to_degrees());
            format!("bike: top {top} u/s, accel {ACCEL}, brake {BRAKE_DECEL} u/s², turn low/high {low:.0}/{high:.0} deg/s")
        }
        ["speed", value] => {
            let Ok(top) = value.parse::<f32>() else {
                return "bike: expected a positive speed in u/s".into();
            };
            if !top.is_finite() || top <= 0.0 {
                return "bike: expected a finite positive speed".into();
            }
            ride.speed_limit = Some(top);
            if let Some(m) = ride.mounted.as_mut() {
                m.speed = m.speed.clamp(-top, top);
            }
            format!("bike: top {top} u/s")
        }
        ["status"] => {
            let m = ride.mounted.as_ref();
            let root = m
                .map(|m| m.root)
                .or_else(|| rider.player.as_deref().and_then(nearest));
            let id = root
                .and_then(|r| ride.chassis.get(&r))
                .map_or_else(|| "none".into(), |id| format!("{id:#010X}"));
            let yaw = m
                .map(|m| m.yaw)
                .or_else(|| {
                    let f = bikes.roots.get(root?).ok()?.2.rotation * Vec3::X;
                    Some((-f.z).atan2(f.x))
                })
                .unwrap_or_default();
            let mounted = m.is_some();
            let speed = m.map_or(0.0, |m| m.speed);
            let degrees = yaw.to_degrees().rem_euclid(360.0);
            format!(
                "bike: mounted={mounted} speed={speed:.1} u/s yaw={degrees:.1} deg collider={id}"
            )
        }
        _ => "bike mount | dismount | wheelie | launch <speed> <up> | crash | hit <dx> <dy> <force> | blast <dx> <dy> <force> | speed [u/s] | cam <yaw_deg> [dist_m] | status (controls: Attack=gas, Block/Zoom=brake/reverse, A/D=steer, W/S=lean forward/back)".into(),
    }
}

fn consume_activate(In(handled): In<bool>, mut consumed: ResMut<ControlConsumeState>) {
    if handled {
        consumed.consume("mod-ride", Control::Activate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bike_is_drawn_between_its_last_two_steps() {
        use bevy::ecs::system::RunSystemOnce;

        let mut world = World::new();
        world.init_resource::<RideToggle>();
        let mut time = Time::<Fixed>::from_duration(std::time::Duration::from_millis(10));
        time.accumulate_overstep(std::time::Duration::from_millis(5));
        world.insert_resource(time);
        let root = world
            .spawn((
                Transform::default(),
                RideMesh {
                    rider: Entity::PLACEHOLDER,
                    seat_rear: None,
                    steer: None,
                    grip_l: None,
                    grip_r: None,
                    peg_l: None,
                    peg_r: None,
                    wheel_f: None,
                    wheel_r: None,
                    display_name: None,
                    stand: None,
                },
            ))
            .id();
        let x = |world: &World| world.get::<Transform>(root).unwrap().translation.x;
        let draw = |world: &mut World| world.run_system_once(draw_between_steps).unwrap();
        let step = |world: &mut World, moved: f32| {
            world.run_system_once(restore_step_pose).unwrap();
            world.get_mut::<Transform>(root).unwrap().translation.x += moved;
            world.run_system_once(keep_step_pose).unwrap();
        };
        draw(&mut world);

        step(&mut world, 2.0);
        draw(&mut world);
        assert_eq!(x(&world), 1.0, "halfway between the last two steps");

        step(&mut world, 2.0);
        assert_eq!(x(&world), 4.0, "the step moved on from its own transform");

        step(&mut world, 1.0);
        step(&mut world, 1.0);
        draw(&mut world);
        assert_eq!(x(&world), 5.5, "two steps in a frame blend the last one");

        step(&mut world, 400.0);
        draw(&mut world);
        assert_eq!(x(&world), 406.0, "a teleport is not blended");

        world.get_mut::<Transform>(root).unwrap().translation.x = 3.0;
        draw(&mut world);
        assert_eq!(x(&world), 3.0, "a move made outside the steps stays");

        // A wheel: turned halfway between steps, but drawn as written near half a turn a step.
        let rest = Transform::IDENTITY;
        let wheel = world.spawn((rest, BikePart("bike_wheel_f"), DrawnSteps { prev: rest, cur: rest, shown: rest })).id();
        let turn = |world: &mut World, to: f32| {
            world.run_system_once(restore_step_pose).unwrap();
            world.get_mut::<Transform>(wheel).unwrap().rotation = Quat::from_rotation_z(to);
            world.run_system_once(keep_step_pose).unwrap();
            world.run_system_once(draw_between_steps).unwrap();
            world.get::<Transform>(wheel).unwrap().rotation
        };
        assert!(turn(&mut world, 1.0).angle_between(Quat::from_rotation_z(0.5)) < 1e-2);
        assert!(turn(&mut world, 3.9).angle_between(Quat::from_rotation_z(3.9)) < 1e-2);
    }

    #[test]
    fn stock_ride_feel_preserves_springs_flight_and_grip() {
        let mut s = Suspension::default();
        assert_eq!(s.feel, RideFeel {
            stiffness: 1.0, damping: 1.0, travel: 1.0, rough_absorption: 0.0,
            steering: 1.0, lean_response: 1.0, terrain_slip_deg: 0.0,
            air_pitch: 1.0, air_gravity: 1.0, landing_absorption: 0.0,
            chase_lag: 1.0, chase_pullback: 1.0,
        });
        assert_eq!(s.compression([Some(0.0); 2], 0.0, 1.0), SAG);
        assert_eq!(s.compression([Some(100.0); 2], 0.0, 1.0), TRAVEL);
        assert_eq!(terrain_slip(0.03, 1.0, 800.0, 1500.0, s.feel, MAX_DT), 0.03);
        let mut z = 100.0;
        s.step(&mut z, [None; 2], 0.0, 686.0, MAX_DT);
        assert!((s.vz + 686.0 * 1.7 * MAX_DT).abs() < 0.001);
    }

    #[test]
    fn ride_feel_scales_contact_and_flight_per_instance() {
        let mut tuned = Suspension {
            feel: RideFeel {
                travel: 1.25, stiffness: 0.8, air_gravity: 0.75, air_pitch: 1.2,
                terrain_slip_deg: 5.0, ..default()
            },
            ..default()
        };
        let mut stock = Suspension::default();
        assert!(tuned.sag(0) > stock.sag(0));
        assert_eq!(tuned.compression([Some(100.0); 2], 0.0, 1.0), TRAVEL.map(|x| x * 1.25));
        for s in [&mut tuned, &mut stock] {
            let mut z = 100.0;
            s.step_with_pitch(&mut z, [None; 2], PitchInput {
                weight_shift: -1.0, ..default()
            }, 686.0, MAX_DT);
        }
        assert!(tuned.vz > stock.vz && tuned.pitch_rate > stock.pitch_rate);
        let slip = |v| terrain_slip(0.0, 1.0, v, 1600.0, tuned.feel, MAX_DT);
        assert!(slip(800.0) < slip(1600.0) && slip(1600.0) < 0.0);
        assert_eq!(slip(0.0), 0.0);
    }

    #[test]
    fn wheel_slip_tracks_lock_and_scrub_in_both_directions() {
        assert_eq!(wheel_slip(0.0, 0.0, true), 0.0);
        assert_eq!(wheel_slip(400.0, 0.0, false), 0.0);
        assert_eq!(wheel_slip(-400.0, 0.0, true), 1.0);
        assert_eq!(wheel_slip(400.0, -100.0, false), 0.25);
    }

    #[test]
    fn side_stand_swings_down_parked_and_up_when_ridden() {
        let mut f = 1.0;
        for _ in 0..10 {
            f = step_stand_fold(f, false, 0.05);
        }
        assert!(f.abs() < 1e-5, "parked: deployed after 0.5 s, got {f}");
        let half = step_stand_fold(0.0, true, 0.15);
        assert!((half - 0.5).abs() < 1e-3, "folds in 0.3 s: {half}");
        assert_eq!(step_stand_fold(1.0, true, 1.0), 1.0);
    }

    #[test]
    fn side_stand_holds_slow_nudges_and_folds_on_real_hits() {
        assert!(!stand_folds(Vec3::new(150.0, 0.0, 0.0)));
        assert!(!stand_folds(Vec3::new(0.0, 0.0, -900.0)), "falling straight down is no hit");
        assert!(stand_folds(Vec3::new(0.0, 400.0, 0.0)));
        // A car coming from the bike's left (+Y when the bike faces +X) shoves it right.
        let (speed, slip, side) = stand_fold_shove(0.0, Vec3::new(0.0, -500.0, 0.0));
        assert!((speed - 300.0).abs() < 1e-3);
        assert!((slip + std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert_eq!(side, -1.0);
        assert!(STAND_LEAN.abs() < 10_f32.to_radians() && STAND_LEAN.abs() > 7_f32.to_radians());
    }

    /// A landing under a mod's limits, without its handling.
    fn tuned_landing(landing: &AirLanding, fall: f32, t: CrashTolerance) -> bool {
        landing_crash(landing, fall, &RideHandling::default(), Some(t))
    }

    fn example_limits() -> CrashTolerance {
        CrashTolerance {
            min_impact_speed: 1350.0,
            head_on_angle: 27.0,
            max_land_fall_speed: 1150.0,
            max_land_pitch: 65.0,
            max_land_lean: 65.0,
            max_land_yaw: 85.0,
            flip_angle: 155.0,
            min_melee_damage: 45.0,
            min_power_damage: 35.0,
            min_blast_damage: 110.0,
            max_blast_distance: 175.0,
        }
    }

    #[test]
    fn tuned_glancing_hit_and_scrape_keep_the_rider() {
        let hit = Vec3::new(1400.0, 1500.0, 0.0);
        let normal = normal_loss(hit, [-1.0, 0.0, 0.0]);
        assert!(normal > example_limits().min_impact_speed);
        assert_eq!(tuned_impact(normal, hit.length(), example_limits()), None);
        assert_eq!(tuned_impact(10.0, 1900.0, example_limits()), None);
    }

    #[test]
    fn tuned_fast_head_on_hit_throws_but_slow_bump_does_not() {
        let into = normal_loss(Vec3::X * 1600.0, [-1.0, 0.0, 0.0]);
        assert_eq!(tuned_impact(into, 1600.0, example_limits()), Some(1600.0));
        assert_eq!(tuned_impact(500.0, 500.0, example_limits()), None);
    }

    #[test]
    fn tuned_landings_are_safe_up_to_the_fall_limit() {
        let crooked = evaluate_air_landing(0.0, 1.3, 0.0, None, 1600.0, Vec3::Z);
        let level = evaluate_air_landing(0.0, 0.0, 0.0, None, 1600.0, Vec3::Z);
        assert!(!tuned_landing(&crooked, 950.0, example_limits()));
        assert!(!tuned_landing(&level, 1100.0, example_limits()));
        assert!(tuned_landing(&level, 2100.0, example_limits()), "too fast for any landing");
    }

    #[test]
    fn tuned_big_fast_crooked_landing_throws() {
        let crooked = evaluate_air_landing(0.0, 0.0, 1.3, None, 1600.0, Vec3::Z);
        assert!(tuned_landing(&crooked, 1400.0, example_limits()));
    }

    #[test]
    fn mod_limits_change_impact_landing_and_inversion_independently() {
        let mut t = example_limits();
        let crooked = evaluate_air_landing(0.0, 1.3, 0.0, None, 1200.0, Vec3::Z);
        assert_eq!(tuned_impact(1200.0, 1200.0, t), None);
        assert!(!tuned_landing(&crooked, 1000.0, t));
        assert!(tuned_flip(0.0, 2.6, t).is_none());
        t.min_impact_speed = 1100.0;
        t.max_land_fall_speed = 900.0;
        t.flip_angle = 145.0;
        assert_eq!(tuned_impact(1200.0, 1200.0, t), Some(1200.0));
        assert!(tuned_landing(&crooked, 1000.0, t));
        assert!(tuned_flip(0.0, 2.6, t).is_some());
        assert!(tuned_flip(-2.6, 0.0, t).is_some());
    }

    #[test]
    fn tuned_knocks_require_heavy_damage_or_a_close_large_blast() {
        let t = example_limits();
        let mut hit = console_knock(false, 1.0, 0.0, 38.0);
        assert!(!hit.passes_limits(t));
        hit.power_attack = true;
        assert!(hit.passes_limits(t));
        hit.force = 20.0;
        assert!(!hit.passes_limits(t));
        let mut blast = console_knock(true, 1.0, 0.0, 500.0);
        blast.blast = Some((150.0, 300.0));
        assert!(!blast.passes_limits(t));
        blast.blast = Some((60.0, 100.0));
        assert!(!blast.passes_limits(t));
        blast.blast = Some((150.0, 100.0));
        assert!(blast.passes_limits(t));
        blast.knockdown = false;
        assert!(blast.passes_limits(t) && !blast.knocks_off());
    }

    #[test]
    fn weak_blasts_do_not_push_out_the_one_that_throws() {
        for actor in [FormId::PLAYER_REF, FormId(42)] {
            let mut feedback = crate::combat::HitFeedback::default();
            feedback.remote_bike_drivers.insert(42, 3);
            let strong = console_knock(true, 1.0, 0.0, 375.0);
            let weak = RideKnock { knockdown: false, ..strong };
            crate::combat::queue_driver_knock(&mut feedback, actor, strong);
            for _ in 0..8 {
                crate::combat::queue_driver_knock(&mut feedback, actor, weak);
            }
            let list = if actor == FormId::PLAYER_REF { &feedback.ride_knocks } else { &feedback.remote_bike_knocks[&(42, 3)] };
            assert_eq!(list.iter().find(|k| k.knocks_off()), Some(&strong));
        }
    }

    #[test]
    fn road_bumps_do_not_throw_the_rider_but_real_jumps_still_can() {
        let land = |pitch_deg: f32, lean_deg: f32| AirLanding {
            clean: pitch_deg.to_radians() <= AIR_LAND_MAX_PITCH
                && lean_deg.to_radians() <= AIR_LAND_MAX_LEAN,
            wheels_first: true,
            nose_up: false,
            pitch_err: pitch_deg.to_radians(),
            lean_err: lean_deg.to_radians(),
            yaw_err: 0.0,
        };
        // The owner's report: a small bump, 32.6 deg pitch, 11.2 deg lean, soft landing.
        assert!(!landing_throws_rider(&land(32.6, 11.2), 120.0));
        // Since 12-17 the same angle is inside the wider landing window, even after a real drop.
        assert!(!landing_throws_rider(&land(32.6, 11.2), 600.0));
        // Past the window after a real drop still crashes.
        assert!(landing_throws_rider(&land(45.0, 11.2), 600.0));
        // Bumps hit mid-corner while leaned (owner's 36.8 and 39.6 deg crashes) are absorbed.
        assert!(!landing_throws_rider(&land(0.8, 36.8), 150.0));
        assert!(!landing_throws_rider(&land(3.2, 39.6), 150.0));
        // Coming down from a wheelie nose-high on a bump (owner's 50.2 deg) is absorbed.
        assert!(!landing_throws_rider(&land(50.2, 15.1), 150.0));
        // A small hop landed badly still crashes.
        assert!(landing_throws_rider(&land(75.0, 10.0), 120.0));
        assert!(landing_throws_rider(&land(5.0, 70.0), 120.0));
        // Clean landings forgive a hard fall (owner's 12-17 clip: level landing at 1089 u/s).
        assert!(!landing_throws_rider(&land(10.0, 5.0), 800.0));
        assert!(!landing_throws_rider(&land(0.3, 6.1), 1089.0));
        assert!(landing_throws_rider(&land(10.0, 5.0), 1900.0));
        // A sloppy landing from the same height still throws.
        assert!(landing_throws_rider(&land(45.0, 5.0), 1089.0));
    }

    fn knock_vel(knock: &RideKnock) -> Vec3 {
        // Bike at rest, facing +X; rider pivot above the bike.
        knock_throw(Vec3::ZERO, Vec3::new(0.0, 0.0, 60.0), Vec3::ZERO, Vec3::ZERO, Vec3::X, knock)
            .throw_vel
    }

    #[test]
    fn knock_melee_from_left_throws_rider_right() {
        // Facing +X, left is +Y: an attacker 80 u to the left.
        let knock = console_knock(false, 0.0, 80.0, 30.0);
        assert!(knock.knocks_off());
        let v = knock_vel(&knock);
        assert!(v.y < -200.0, "thrown right (-Y): {v:?}");
        assert!(v.x.abs() < 1.0, "no fore/aft push: {v:?}");
        assert!(v.z > 0.0);
        // The bike slides right too and tips onto its right side.
        let (speed, slip, side) = knock_bike_shove(0.0, Vec3::ZERO, &knock);
        assert!(speed > 0.0);
        assert!((slip + FRAC_PI_2).abs() < 1e-3, "slip {slip}");
        assert_eq!(side, -1.0);
    }

    #[test]
    fn knock_explosion_behind_launches_forward_and_higher_than_melee() {
        let blast = console_knock(true, -100.0, 0.0, 30.0);
        let melee = console_knock(false, -100.0, 0.0, 30.0);
        assert!(blast.knocks_off() && melee.knocks_off());
        let (vb, vm) = (knock_vel(&blast), knock_vel(&melee));
        assert!(vb.x > 0.0 && vm.x > 0.0, "forward: {vb:?} {vm:?}");
        assert!(vb.z > vm.z, "higher: {vb:?} vs {vm:?}");
        assert!(vb.y.abs() < 1.0);
        // A frag grenade's force: the rider rises about a metre.
        let frag = knock_vel(&console_knock(true, -100.0, 0.0, 375.0));
        assert!(frag.x > 300.0 && frag.x < 450.0, "{frag:?}");
        assert!(frag.z > 200.0 && frag.z < 300.0, "{frag:?}");
    }

    #[test]
    fn knock_adds_bike_momentum() {
        let knock = console_knock(false, 0.0, 80.0, 30.0);
        let still = knock_vel(&knock);
        let moving = knock_throw(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 60.0),
            Vec3::new(600.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::X,
            &knock,
        )
        .throw_vel;
        assert!((moving.x - still.x - 600.0).abs() < 1e-3);
        assert!((moving.y - still.y).abs() < 1e-3);
    }

    #[test]
    fn knock_weak_hit_keeps_rider_mounted() {
        assert!(!console_knock(false, 0.0, 80.0, 8.0).knocks_off());
        assert!(!melee_knocks_off(KNOCK_MELEE_DAMAGE - 0.1, false));
        assert!(melee_knocks_off(KNOCK_MELEE_DAMAGE, false));
        // A weak power attack or a large creature's blow still does.
        assert!(melee_knocks_off(5.0, true));
        // A blast the vanilla rule would not lay down does not.
        let blast = RideKnock { knockdown: false, ..console_knock(true, -100.0, 0.0, 500.0) };
        assert!(!blast.knocks_off());
    }

    #[test]
    fn ride_limit_cuts_forward_and_reverse_but_preserves_coast_braking_and_steering() {
        let input = RideControls { gas: 1.0, steer: 0.5, ..Default::default() };
        let step = |v, c: RideControls, power| {
            let c = c.limited(v, power);
            assert_eq!(c.steer, 0.5);
            next_speed(v, c.gas, c.brake, true, MAX_SPEED, MAX_DT)
        };
        let brake = RideControls { gas: 0.0, brake: 1.0, ..input };
        assert_eq!(step(0.0, input, 0.0), 0.0);
        assert_eq!(step(0.0, brake, 0.0), 0.0);
        assert_eq!(step(0.0, input, 0.5), step(0.0, input, 1.0) * 0.5);
        assert_eq!(step(200.0, input, 0.0), 200.0 - COAST_DECEL * MAX_DT);
        assert!(step(200.0, brake, 0.0) < step(200.0, input, 0.0));
        assert!(step(-50.0, brake, 0.0) > -50.0);
    }

    #[test]
    fn wobble_off_cancels_both_riders_and_repeating_limits_keeps_their_progress() {
        let (mut app, _) = air_test_scene();
        let other = app.world_mut().spawn_empty().id();
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.parked.insert(other, Suspension::default());
        assert!(ride.reserve_driver(other, 42));
        let limits = [100.0, 400.0];
        ride.set_wobble(limits);
        let mut w = Wobble::default();
        w.hit(400.0, limits, true);
        assert!(!w.step(0.0, 1.0, 900.0, false, 0.02));
        ride.mounted.as_mut().unwrap().wobble = w;
        ride.remote_bikes.get_mut(&other).unwrap().wobble = w;
        ride.set_wobble(limits);
        assert!(ride.mounted.as_ref().unwrap().wobble.lean() > 0.0);
        assert!(ride.remote_bikes[&other].wobble.lean() > 0.0);
        ride.set_wobble([0.0; 2]);
        ride.set_wobble(limits);
        for mut state in [ride.mounted.as_ref().unwrap().wobble, ride.remote_bikes[&other].wobble] {
            for _ in 0..300 {
                assert!(!state.step(0.0, 1.0, 900.0, false, 0.02));
                assert_eq!((state.lean(), state.bars()), (0.0, 0.0));
            }
        }
    }

    #[test]
    fn bike_gate_only_the_mirrored_driver_at_the_bars_can_tap() {
        let (mut app, root) = aimed_owner_bike();
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.set_coop_guest(true);
        ride.set_local_pillion(Some(root), None);
        ride.set_driver_elsewhere(root, Some(42));
        ride.set_guest_driver_speed(Some(0.));
        assert!(!ride.guest_at_bars(root));
        ride.set_driver_elsewhere(root, Some(FormId::PLAYER_REF.0));
        assert!(ride.guest_at_bars(root));
        ride.set_guest_driver_speed(None);
        assert!(!ride.guest_at_bars(root));
    }

    #[test]
    fn bike_gate_keeps_reverse_wheelie_and_both_reservations() {
        let (mut app, root, _) = guest_at_bars();
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.set_pillion(root, Some(43));
        let seats = ride.gate_seats(root).unwrap();
        let suspension = ride.parked.get_mut(&root).unwrap();
        suspension.pitch = 0.32;
        suspension.pitch_mode = PitchMode::Wheelie;
        suspension.pitch_rate = 0.2;
        suspension.wheelbase_m = 1.6;
        assert!((ride.gate_lift(root) - 0.8 * UNITS_PER_M * 0.32_f32.sin()).abs() < 0.001);
        let bike = ride.remote_bikes.get_mut(&root).unwrap();
        bike.speed = -125.;
        bike.lean = 0.12;
        bike.weight = -0.8;
        bike.yaw = Some(1.);
        bike.flight_yaw = Some(1.2);
        let rotation = bike_rotation(-0.4, 0.32, 0.12);
        bike.age = 0.39;
        ride.turn_remote_at_gate(root, rotation, (2, 77), 42, 1);
        let bike = &ride.remote_bikes[&root];
        assert_eq!((bike.speed, bike.lean, bike.weight), (-125., 0.12, -0.8));
        assert!((bike.flight_yaw.unwrap() + 0.2).abs() < 0.001);
        assert_eq!(bike.last_rotation, Some(rotation));
        assert!(ride.awaiting_gate_driver(root));
        ride.confirm_gate_drivers(|_, _| Some((2, 77, 7)));
        assert!(!ride.resume_gate_driver(root, 2));
        ride.gate_driver_ready(root, 1, 42, 1);
        ride.gate_driver_ready(root, 2, 42, 3);
        ride.gate_driver_ready(root, 2, 41, 1);
        assert!(!ride.resume_gate_driver(root, 2));
        ride.gate_driver_ready(root, 2, 42, 1);
        assert!(ride.awaiting_gate_driver(root));
        assert!(!ride.resume_gate_driver(root, 1));
        assert!(ride.resume_gate_driver(root, 2));
        ride.drive_remote(root, 0.5, -0.3, 0., false);
        assert_eq!(ride.remote_bikes[&root].age, 0.);
        assert_eq!(ride.remote_bikes[&root].controls.steer, -0.3);
        assert!(!ride.awaiting_gate_driver(root));
        let s = &ride.parked[&root];
        assert!(matches!(s.pitch_mode, PitchMode::Wheelie));
        assert_eq!((s.pitch, s.pitch_rate), (0.32, 0.2));
        assert_eq!(ride.gate_seats(root), Some(seats));
        ride.set_pillion(root, None);
        ride.set_pillion(root, Some(43));
        assert_ne!(ride.gate_seats(root), Some(seats));
    }

    #[test]
    fn missing_gate_driver_leaves_a_parked_bike() {
        let (mut app, root, bridge) = guest_at_bars();
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Seated);
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.confirm_gate_drivers(|_, _| Some((2, 77, 7)));
        ride.turn_remote_at_gate(root, Quat::IDENTITY, (2, 77), 42, 2);
        assert!(ride
            .expire_gate_drivers(GATE_DRIVER_TIMEOUT - 1.)
            .is_empty());
        assert!(ride.awaiting_gate_driver(root));
        assert!(ride.host_pillion_live());
        assert_eq!(ride.expire_gate_drivers(1.), [(root, 2, 77)]);
        assert!(ride.remote_driver(root).is_none());
        assert!(!ride.host_pillion_live());
        assert!(ride.parked[&root].settle.is_some());
        assert!(!ride.awaiting_gate_driver(root));
        assert!(ride.expire_gate_drivers(GATE_DRIVER_TIMEOUT).is_empty());
    }

    #[test]
    fn door_placement_keeps_the_scaled_marker_and_chase_on_the_same_root() {
        fn place(mut placement: DoorPlacement, mut player: ResMut<Player>) {
            let root = placement.ride.as_ref().unwrap().mounted_root().unwrap();
            assert!(placement.place(
                root, [200., 300., 10.], Quat::IDENTITY.to_array(), &mut player,
            ));
        }
        fn snapshot(bikes: Bikes, ride: Res<RideToggle>) -> DoorRide {
            bikes.door_ride(&ride).unwrap()
        }
        let (mut app, root) = aimed_owner_bike();
        let world = app.world_mut();
        world.entity_mut(root).insert(crate::vehicle_custom::VehicleHandleToken(7));
        assert_eq!(console_reply(world, "mount".into()), "bike: mounted");
        {
            let mut ride = world.resource_mut::<RideToggle>();
            let m = ride.mounted.as_mut().unwrap();
            m.speed = 500.;
            m.wobble.hit(400.0, [100.0, 400.0], true);
            m.wobble.step(0.0, 1.0, m.speed, false, 0.05);
            assert!(m.wobble.lean() > 0.0 && m.wobble.bars() > 0.0);
            m.suspension.vz = 300.;
            m.chase = Some(Chase { yaw: 2., ..default() });
        }
        world.resource_mut::<PlayerSeat>().travelled();
        world.run_system_cached(place).unwrap();
        let snapshot = world.run_system_cached(snapshot).unwrap();
        assert_eq!(snapshot.token.get(), 7);
        assert_eq!(snapshot.root, root);
        assert_eq!(snapshot.pos, [200., 300., 10.]);
        assert!((snapshot.seat[2] - 40.).abs() < 0.001);
        let seat = world.resource::<PlayerSeat>();
        assert!(seat.game && seat.seated && !seat.moved_away && !seat.leave);
        assert_eq!(seat.hold, Some(world.resource::<Player>().feet));
        let m = world.resource::<RideToggle>().mounted.as_ref().unwrap();
        assert_eq!(m.pos, Vec3::from_array(snapshot.pos));
        assert_eq!((m.speed, m.suspension.vz), (0., 0.));
        assert_eq!((m.wobble.lean(), m.wobble.bars()), (0.0, 0.0));
        let mut fresh = m.wobble;
        fresh.hit(400.0, [100.0, 400.0], true);
        fresh.step(0.0, 1.0, 500.0, false, 0.05);
        assert!(fresh.lean() > 0.0);
        assert_eq!(m.chase.as_ref().unwrap().yaw, m.yaw);
        assert!(m.pose.rider.distance(Vec3::new(200., 300., 50.)) < 0.001);
        assert!((m.pose.heading - FRAC_PI_2).abs() < 0.001);
    }

    #[test]
    fn forced_driver_exit_releases_only_the_requested_seat() {
        use crate::codemod_p2d::Phase2dBridge;
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        use fnv_codemod::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost};

        let (mut app, root) = aimed_owner_bike();
        let world = app.world_mut();
        let bridge = Phase2dBridge::new();
        let owner = OwnerScope::new(SessionEpoch(1), "ride", InstanceGeneration(1), TierKind::Gameplay);
        world.insert_resource(bridge.clone());
        world.entity_mut(root).insert((RideOwner(owner.clone()), crate::vehicle_custom::VehicleHandleToken(7)));
        assert_eq!(console_reply(world, "mount".into()), "bike: mounted");
        world.resource_mut::<RideToggle>().set_pillion(root, Some(42));
        world.run_system_cached(sync_ride_state).unwrap();
        let actor = FormId::PLAYER_REF.0;
        let m = bridge.actor_ride(&owner, actor).unwrap();
        let passenger = bridge.actor_ride(&owner, 42).unwrap();
        assert_eq!(passenger.token, m.token);
        assert_ne!(passenger.generation, m.generation);
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::ForceMeshExit { token: m.token, actor, generation: m.generation },
        }]);
        world.run_system_cached(force_driver_exit).unwrap();
        world.run_system_cached(sync_ride_state).unwrap();
        assert!(!world.resource::<RideToggle>().is_mounted());
        assert!(world.resource::<PlayerSeat>().hold.is_none());
        assert!(bridge.actor_ride(&owner, actor).is_none());
        assert_eq!(bridge.actor_ride(&owner, 42), Some(passenger));
        let events = bridge.take_mount_events(&owner);
        assert_eq!(events.len(), 3);
        assert!(events[2].forced && !events[2].mounted);
        assert_eq!(events[2].mount, m);
    }

    #[test]
    fn a_mod_can_take_another_player_who_drives_off_its_bike() {
        use crate::codemod_p2d::Phase2dBridge;
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        use fnv_codemod::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost};

        let (mut app, root) = aimed_owner_bike();
        let world = app.world_mut();
        let bridge = Phase2dBridge::new();
        let owner = OwnerScope::new(SessionEpoch(1), "ride", InstanceGeneration(1), TierKind::Gameplay);
        world.insert_resource(bridge.clone());
        world.entity_mut(root).insert((RideOwner(owner.clone()), crate::vehicle_custom::VehicleHandleToken(7)));
        {
            let mut ride = world.resource_mut::<RideToggle>();
            ride.parked.entry(root).or_default();
            assert!(ride.reserve_driver(root, 42));
        }
        world.run_system_cached(sync_ride_state).unwrap();
        // The mod hears who drives, and names them with that generation.
        let told = bridge.take_mount_events(&owner);
        assert!(told.iter().any(|e| e.mounted && e.mount.actor == 42), "{told:?}");
        let m = bridge.actor_ride(&owner, 42).unwrap();
        let step = bridge.remote_ride_step(&owner, m.token).unwrap();
        assert_eq!(step.generation, m.generation);
        assert_eq!(step.speed_kmh, 0.);
        assert!(!step.waiting);
        assert_eq!(world.resource::<RideToggle>().remote_generation(root), Some(m.generation));
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::ForceMeshExit { token: m.token, actor: 42, generation: m.generation },
        }]);
        assert!(bridge.mesh_exit_requested(42, 7, m.generation));
        // As the host's seats do then (`vehicle_passengers::release_mesh_passengers`).
        world.resource_mut::<RideToggle>().release_driver(root);
        bridge.confirm_mesh_exit(42, m.generation);
        assert!(bridge.remote_ride_step(&owner, m.token).is_none());
        world.run_system_cached(sync_ride_state).unwrap();
        assert!(bridge.actor_ride(&owner, 42).is_none());
        let told = bridge.take_mount_events(&owner);
        assert!(told.iter().any(|e| e.forced && !e.mounted && e.mount.actor == 42), "{told:?}");
    }

    #[test]
    fn guest_ride_snapshot_preserves_reverse_and_seat_frame() {
        use crate::codemod_p2d::Phase2dBridge;
        use fnv_codemod::phase2d::Phase2dHost;

        let (mut app, root) = aimed_owner_bike();
        let bridge = Phase2dBridge::new();
        let world = app.world_mut();
        world.insert_resource(bridge.clone());
        world.entity_mut(root).insert(VehicleAssetName("bike.glb".into()));
        let pose = RidePose {
            rider: Vec3::new(1., 2., 3.),
            eye: Vec3::new(1., 2., 52.),
            bike_frame: Quat::from_rotation_z(0.5),
            ..Default::default()
        };
        {
            let mut ride = world.resource_mut::<RideToggle>();
            ride.set_coop_guest(true);
            ride.set_local_pillion(Some(root), Some(pose));
            ride.set_guest_driver_speed(Some(-36.));
        }
        world.run_system_cached(sync_ride_state).unwrap();
        let state = bridge.get_ride_state().unwrap();
        assert_eq!(state.speed_kmh, 36.);
        assert_eq!(state.motion.signed_speed, -10. * UNITS_PER_M);
        assert_eq!(state.motion.seat, pose.rider.to_array());
        assert_eq!(state.motion.seat_rotation, pose.bike_frame.to_array());
        assert_eq!(state.motion.eye, pose.eye.to_array());

        // Bank and pitch as the host's own rider has them: the bike is drawn from the same two.
        for (yaw, pitch, bank) in [(0.7, 0.2, 0.4), (-2.6, -0.3, -0.6), (3.0, 0.0, 0.0)] {
            let bike_frame = bike_frame_from_rotation(bike_rotation(yaw, pitch, bank));
            {
                let mut ride = world.resource_mut::<RideToggle>();
                ride.set_local_pillion(Some(root), Some(RidePose { bike_frame, ..pose }));
                ride.set_guest_driver_speed(Some(36.));
            }
            world.run_system_cached(sync_ride_state).unwrap();
            let motion = bridge.get_ride_state().unwrap().motion;
            assert!((motion.bank - bank).abs() < 2e-3, "bank {} not {bank}", motion.bank);
            assert!((motion.pitch - pitch).abs() < 2e-3, "pitch {} not {pitch}", motion.pitch);
        }
    }

    #[test]
    fn local_ride_snapshot_tracks_mount_and_dismount() {
        use crate::codemod_p2d::Phase2dBridge;
        use fnv_codemod::phase2d::Phase2dHost;

        let (mut app, root) = aimed_owner_bike();
        let bridge = Phase2dBridge::new();
        let world = app.world_mut();
        world.insert_resource(bridge.clone());
        let asset = "assets/meshes/piper.glb";
        world.entity_mut(root).insert(VehicleAssetName(asset.into()));
        assert_eq!(console_reply(world, "mount".into()), "bike: mounted");
        {
            let mut ride = world.resource_mut::<RideToggle>();
            let bike = ride.mounted.as_mut().unwrap();
            bike.speed = -10.0 * UNITS_PER_M;
            bike.controls.gas = 0.75;
            bike.controls.brake = 0.25;
            bike.contacts[1] = fnv_codemod::phase2d::RideWheel {
                grounded: true, point: [12.0, 23.0, 34.0], slip: 0.6, surface: "sand",
            };
        }
        world.run_system_cached(sync_ride_state).unwrap();
        let state = bridge.get_ride_state().unwrap();
        assert_eq!(state.speed_kmh, 36.0);
        assert!(!state.wheels[0].grounded);
        assert!(state.wheels[1].grounded);
        assert_eq!(state.wheels[1].point, [12.0, 23.0, 34.0]);
        assert_eq!(state.wheels[1].surface, "sand");
        assert_eq!(state.wheels[1].slip, 0.6);
        assert_eq!(state.motion.signed_speed, -10.0 * UNITS_PER_M);
        assert_eq!(state.motion.view, None);
        let view = (true, [1.0, 2.0, 3.0], Quat::IDENTITY.to_array());
        let generation = state.motion.generation;
        assert!(bridge.record_ride_view(generation, view).is_empty());
        world.run_system_cached(sync_ride_state).unwrap();
        assert_eq!(bridge.get_ride_state().unwrap().motion.view, Some(view));
        // A skipped camera pass and an old mount must both yield no view.
        world.run_system_cached(sync_ride_state).unwrap();
        assert_eq!(bridge.get_ride_state().unwrap().motion.view, None);
        assert!(bridge.record_ride_view(generation.wrapping_sub(1), view).is_empty());
        world.run_system_cached(sync_ride_state).unwrap();
        assert_eq!(bridge.get_ride_state().unwrap().motion.view, None);
        assert_eq!(state.asset, asset);
        assert_eq!(state.power_key, asset);
        assert_eq!((state.throttle, state.brake), (0.75, 0.25));
        assert_eq!(console_reply(world, "dismount".into()), "bike: dismounted");
        world.run_system_cached(sync_ride_state).unwrap();
        assert!(bridge.get_ride_state().is_none());
    }

    #[test]
    fn knock_queue_from_combat_crashes_the_mounted_rider() {
        let (mut app, root) = aimed_owner_bike();
        app.init_resource::<crate::combat::HitFeedback>();
        assert_eq!(console_reply(app.world_mut(), "mount".into()), "bike: mounted");
        assert_eq!(
            console_reply(app.world_mut(), "hit 0 80 8".into()),
            "bike: melee force=8.0 too weak, still mounted"
        );
        assert!(app.world().resource::<RideToggle>().mounted.is_some());
        app.world_mut()
            .resource_mut::<crate::combat::HitFeedback>()
            .ride_knocks
            .push(console_knock(false, 0.0, 80.0, 8.0));
        let _ = app.world_mut().run_system_cached(knock_off);
        assert!(app.world().resource::<RideToggle>().mounted.is_some(), "weak hit keeps the rider on");
        // A strong blow from the bike's own left (this scene's bike does not face +X).
        let yaw = app.world().resource::<RideToggle>().mounted.as_ref().unwrap().yaw;
        let left = Quat::from_rotation_z(yaw) * Vec3::Y * 80.0;
        app.world_mut()
            .resource_mut::<crate::combat::HitFeedback>()
            .ride_knocks
            .push(console_knock(false, left.x, left.y, 40.0));
        let _ = app.world_mut().run_system_cached(knock_off);
        let ride = app.world().resource::<RideToggle>();
        assert!(ride.mounted.is_none(), "strong hit knocks the rider off");
        let downed = ride.downed.get(&root).expect("bike downed");
        assert_eq!(downed.target_lean.signum(), -1.0, "tips away from the hit");
        assert!(app.world().resource::<crate::combat::HitFeedback>().ride_knocks.is_empty());
    }

    #[test]
    fn a_queued_blast_does_not_follow_a_local_remount_between_steps() {
        let (mut app, root) = aimed_owner_bike();
        let world = app.world_mut();
        world.init_resource::<crate::combat::HitFeedback>();
        assert_eq!(console_reply(world, "mount".into()), "bike: mounted");
        let old = world.resource::<RideToggle>().driver_generation;
        world.run_system_cached(tell_combat).unwrap();
        let blast = console_knock(true, 0.0, 80.0, 375.0);
        crate::combat::queue_ride_knock(&mut world.resource_mut::<crate::combat::HitFeedback>(), blast);
        assert_eq!(console_reply(world, "dismount".into()), "bike: dismounted");
        assert!(!world.resource::<crate::combat::HitFeedback>().on_bike);
        world.resource_mut::<Player>().feet = [0., -110., 0.];
        assert_eq!(console_reply(world, "mount".into()), "bike: mounted");
        assert_ne!(world.resource::<RideToggle>().driver_generation, old);
        assert!(world.resource::<crate::combat::HitFeedback>().on_bike);
        world.resource_mut::<RideToggle>().set_pillion(root, Some(43));
        world.run_system_cached(knock_off).unwrap();
        assert_eq!(world.resource::<RideToggle>().mounted_root(), Some(root));
        assert!(!world.resource::<RideToggle>().has_thrown_guests());
        crate::combat::queue_ride_knock(&mut world.resource_mut::<crate::combat::HitFeedback>(), blast);
        world.run_system_cached(knock_off).unwrap();
        assert!(world.resource::<RideToggle>().is_being_thrown(43));
    }

    #[test]
    fn a_crash_of_the_own_bike_throws_whoever_sits_behind_too() {
        for behind in [None, Some(43)] {
            let (mut app, root) = aimed_owner_bike();
            assert_eq!(console_reply(app.world_mut(), "mount".into()), "bike: mounted");
            app.world_mut().resource_mut::<RideToggle>().set_pillion(root, behind);
            app.world_mut().resource_mut::<RideToggle>().mounted.as_mut().unwrap().speed = 900.0;
            assert!(console_reply(app.world_mut(), "crash".into()).contains("crashed"));
            let mut ride = app.world_mut().resource_mut::<RideToggle>();
            assert_eq!(behind.map(|actor| ride.is_being_thrown(actor)), behind.map(|_| true));
            let off = ride.take_thrown_guests();
            assert_eq!(off.iter().map(|t| (t.root, t.actor)).collect::<Vec<_>>(),
                behind.map(|actor| (root, actor)).into_iter().collect::<Vec<_>>());
            for t in off {
                assert!(Vec3::from(t.velocity).length() > 100.0, "as fast as the driver: {:?}", t.velocity);
            }
        }
    }

    /// A blast right under the rider, as strong as a frag grenade's: combat is told to leave the fall to
    /// the bike, which throws the rider well clear of it and not straight up.
    #[test]
    fn a_blast_leaves_the_rider_to_the_bikes_own_throw() {
        let (mut app, root) = aimed_owner_bike();
        app.init_resource::<crate::combat::HitFeedback>();
        let on_bike = |app: &mut App| {
            app.world_mut().run_system_cached(tell_combat).unwrap();
            app.world().resource::<crate::combat::HitFeedback>().on_bike
        };
        assert!(!on_bike(&mut app));
        assert_eq!(console_reply(app.world_mut(), "mount".into()), "bike: mounted");
        assert!(on_bike(&mut app));
        let blast = RideKnock { dir: [0.0, 0.0, 1.0], ..console_knock(true, 0.0, 80.0, 375.0) };
        app.world_mut().resource_mut::<crate::combat::HitFeedback>().ride_knocks.push(blast);
        app.world_mut().resource_mut::<RideToggle>().set_pillion(root, Some(43));
        let _ = app.world_mut().run_system_cached(knock_off);
        assert!(app.world().resource::<RideToggle>().downed.contains_key(&root));
        let off = app.world_mut().resource_mut::<RideToggle>().take_thrown_guests();
        assert_eq!(off.iter().map(|t| (t.root, t.actor)).collect::<Vec<_>>(), [(root, 43)], "and whoever sits behind");
        assert!(!on_bike(&mut app));

        let thrown = knock_throw(Vec3::ZERO, Vec3::Z * 60.0, Vec3::ZERO, Vec3::ZERO, Vec3::X, &blast).throw_vel;
        assert!(thrown.x > thrown.z && thrown.z > 100.0, "{thrown}");
    }

    #[test]
    fn a_blast_overtaken_by_death_or_a_throw_cannot_launch_the_passenger() {
        for died in [false, true] {
            let (mut app, root) = aimed_owner_bike();
            let world = app.world_mut();
            world.init_resource::<crate::combat::HitFeedback>();
            assert_eq!(console_reply(world, "mount".into()), "bike: mounted");
            world.resource_mut::<RideToggle>().set_pillion(root, Some(43));
            let blast = console_knock(true, 0.0, 80.0, 375.0);
            crate::combat::queue_ride_knock(&mut world.resource_mut::<crate::combat::HitFeedback>(), blast);
            let mut script = ScriptState::over_no_plugins();
            let game = &mut script.rt.as_mut().unwrap().game;
            if died {
                game.kill(FormId::PLAYER_REF, None);
                assert!(game.is_dead(FormId::PLAYER_REF));
            } else {
                assert!(game.knock_down(FormId::PLAYER_REF, None, [0., 0., 200.]));
            }
            world.insert_resource(script);
            world.run_system_cached(knock_off).unwrap();
            let ride = world.resource::<RideToggle>();
            assert!(!ride.has_thrown_guests() && !ride.downed.contains_key(&root));
            assert!(world.resource::<crate::combat::HitFeedback>().ride_knocks.is_empty());
        }
    }

    fn owner_drive_scene() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .add_plugins(CodemodRidePlugin)
            .init_resource::<Time<Fixed>>()
            .init_resource::<PlayerSeat>()
            .init_resource::<PhysState>();
        let w = app.world_mut();
        assert!(w.resource_mut::<PhysState>().world.add_static_box(
            500,
            [0., 0., -5.],
            [500., 500., 5.]
        ));
        let tf = Transform::from_xyz(0., 100., 0.)
            .with_rotation(Quat::from_rotation_y(FRAC_PI_2))
            .with_scale(Vec3::splat(70.));
        let root = w.spawn((tf, Visibility::Inherited)).id();
        let rider = w
            .spawn((Transform::from_xyz(0., 40. / 70., 0.), ChildOf(root)))
            .id();
        w.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: None,
            grip_l: None,
            grip_r: None,
            peg_l: None,
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });
        (app, root)
    }

    #[test]
    fn ride_menu_host_does_not_park_a_guest_bike() {
        let (mut app, root) = owner_drive_scene();
        let w = app.world_mut();
        settle_owner_bike(w);
        let mut ride = w.resource_mut::<RideToggle>();
        assert!(ride.reserve_driver(root, 42));
        ride.drive_remote(root, 0.8, 0.2, 0.0, false);
        ride.shift_remote(root, -0.5);
        w.insert_resource(State::new(PlayState::Menu));
        w.insert_resource(crate::coop_hold::CoopHold::of(&[true], true));
        w.run_schedule(FixedUpdate);
        assert_eq!(w.resource::<RideToggle>().remote_bikes[&root].age, 0.0);
        w.insert_resource(crate::coop_hold::CoopHold::of(&[false], true));
        w.run_schedule(FixedUpdate);
        let bike = &w.resource::<RideToggle>().remote_bikes[&root];
        assert!(bike.age > 0.0);
        assert_eq!((bike.controls.gas, bike.controls.steer, bike.weight), (0.8, 0.2, -0.5));
        let age = bike.age;
        let mut ride = w.resource_mut::<RideToggle>();
        ride.release_remote_input(root);
        let bike = &ride.remote_bikes[&root];
        assert_eq!((bike.controls, bike.weight, bike.age), (RideControls::default(), 0.0, age));
    }

    #[test]
    fn ride_menu_guest_sends_neutral_even_without_a_fixed_step() {
        let (mut app, root) = aimed_owner_bike();
        let w = app.world_mut();
        let mut ride = w.resource_mut::<RideToggle>();
        ride.coop_guest = true;
        ride.set_local_pillion(Some(root), None);
        ride.guest_controls = RideControls { gas: 1.0, brake: 0.2, steer: 0.6, weight_shift: -1.0, handbrake: true };
        w.insert_resource(State::new(PlayState::Dialogue));
        w.insert_resource(crate::coop_hold::CoopHold::of(&[false], true));
        w.run_schedule(Update);
        let ride = w.resource::<RideToggle>();
        assert_eq!(ride.bike_input(), (0.0, 0.0, 0.0, false));
        assert_eq!(ride.rider_weight(), 0.0);
    }

    #[test]
    fn owner_drive_parked_drop() {
        let (mut app, root) = owner_drive_scene();
        let w = app.world_mut();
        w.resource_mut::<Time<Fixed>>()
            .advance_by(std::time::Duration::from_secs_f32(1. / 60.));
        w.run_schedule(FixedUpdate);
        let first = w.get::<Transform>(root).unwrap().translation.y;
        assert!((0.0..100.0).contains(&first), "first tick height {first}");
        settle_owner_bike(w);
        let height = w.get::<Transform>(root).unwrap().translation.y;
        assert!(height.abs() < 1., "parked height {height}");
    }

    fn settle_owner_bike(w: &mut World) {
        for _ in 0..180 {
            w.resource_mut::<Time<Fixed>>()
                .advance_by(std::time::Duration::from_secs_f32(1. / 60.));
            w.run_schedule(FixedUpdate);
        }
    }

    fn aimed_owner_bike() -> (App, Entity) {
        let (mut app, root) = owner_drive_scene();
        app.init_resource::<PlayerControl>()
            .init_resource::<Target>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 40.0,
                feet: [0., -110., 0.],
                body_eye: None,
                body_view: None,
                placed: None,
            });
        let w = app.world_mut();
        settle_owner_bike(w);
        let at = w.get::<Transform>(root).unwrap().translation;
        w.spawn((
            ChildOf(root),
            Aabb {
                center: Vec3::ZERO.into(),
                half_extents: Vec3::splat(10.).into(),
            },
            GlobalTransform::from_translation(at + Vec3::Y * 40.),
            InheritedVisibility::VISIBLE,
            Visibility::Inherited,
        ));
        (app, root)
    }

    /// Third person beside a bike with the reticle past it: the prompt and Activate were dead for the host.
    #[test]
    fn a_bike_beside_the_player_is_offered_in_third_person_with_the_reticle_past_it() {
        let (mut app, root) = aimed_owner_bike();
        app.world_mut().resource_mut::<Player>().heading = std::f32::consts::PI;
        app.update();
        assert!(app.world().resource::<Target>().0.is_none(), "first person looks away from it");
        app.world_mut().resource_mut::<PlayerControl>().pov = crate::control::Pov::Third;
        app.update();
        let w = app.world();
        let hit = w.resource::<Target>().0.as_ref().expect("offered in third person");
        assert_eq!(hit.form_id, w.resource::<RideToggle>().chassis[&root]);
    }

    #[test]
    fn a_grey_prompt_stops_getting_on_the_bike_behind_it_but_not_getting_off() {
        let (mut app, root) = aimed_owner_bike();
        let press_under_grey = |app: &mut App| {
            let world = app.world_mut();
            world.resource_mut::<Target>().0 = None;
            let mut held = world.resource_mut::<ControlConsumeState>();
            held.clear_frame();
            held.request_prompt(0, "tools".into(), crate::reticle::Prompt {
                action: "Locked".into(), grey: true, ..Default::default()
            });
            held.show_prompt(true);
            let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::KeyE);
            app.update();
            app.world().resource::<RideToggle>().mounted_root()
        };
        assert_eq!(press_under_grey(&mut app), None);
        use_frame(&mut app, true);
        assert_eq!(app.world().resource::<RideToggle>().mounted_root(), Some(root));
        assert_eq!(press_under_grey(&mut app), None, "the rider still gets off");
    }

    #[test]
    fn parked_bike_pick_shows_bound_ride_prompt() {
        let (mut app, root) = aimed_owner_bike();
        app.update();
        let w = app.world();
        let hit = w.resource::<Target>().0.as_ref().unwrap();
        assert_eq!(hit.form_id, w.resource::<RideToggle>().chassis[&root]);
        assert!(hit.prompted());
        let bindings = w.resource::<crate::bindings::Bindings>();
        let sim = crate::sim::SimState::over_placed([]);
        let prompt = crate::reticle::Prompt::bound(hit, &sim, Some(bindings));
        assert_eq!(prompt.action, "Ride");
        assert_eq!(prompt.name, "Motorcycle");
        assert_eq!(prompt.key, bindings.prompt(Control::Activate));

        // Stand in for find_target picking a nearer reference on the next frame.
        let mut nearer = hit.clone();
        nearer.form_id = 501;
        nearer.distance = 1.0;
        nearer.action = Action::Open;
        nearer.name = "Door".into();
        app.world_mut().resource_mut::<Target>().0 = Some(nearer.clone());
        app.update();
        assert_eq!(app.world().resource::<Target>().0.as_ref(), Some(&nearer));
    }

    /// A bike the player aims at, held by a mod, and a frame of Activate or none.
    fn held_bike() -> (App, Entity, crate::codemod_p2d::Phase2dBridge) {
        use fnv_codemod::phase2d::Phase2dCommand;
        let (mut app, root) = aimed_owner_bike();
        let bridge = crate::codemod_p2d::Phase2dBridge::new();
        let world = app.world_mut();
        world.insert_resource(bridge.clone());
        world.entity_mut(root).insert(crate::vehicle_custom::VehicleHandleToken(7));
        tell_ride(&bridge, Phase2dCommand::HoldUse { token: HandleToken::new(7).unwrap(), hold: true });
        (app, root, bridge)
    }

    fn ride_mod() -> fnv_codemod::modifiers::OwnerScope {
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        OwnerScope::new(SessionEpoch(1), "ride", InstanceGeneration(1), TierKind::Gameplay)
    }

    fn tell_ride(bridge: &crate::codemod_p2d::Phase2dBridge, command: fnv_codemod::phase2d::Phase2dCommand) {
        use fnv_codemod::phase2d::{Phase2dAction, Phase2dHost};
        bridge.apply_actions(&[Phase2dAction::Command { owner: ride_mod(), command }]);
    }

    fn use_frame(app: &mut App, press: bool) {
        let world = app.world_mut();
        world.resource_mut::<Target>().0 = None;
        world.resource_mut::<ControlConsumeState>().clear_frame();
        let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        if press {
            keys.press(KeyCode::KeyE);
        }
        app.update();
    }

    fn seat_now(app: &mut App, bridge: &crate::codemod_p2d::Phase2dBridge, seat: Option<u8>) -> UseState {
        use fnv_codemod::phase2d::{Phase2dCommand, Phase2dHost};
        let token = HandleToken::new(7).unwrap();
        tell_ride(bridge, Phase2dCommand::SeatPlayer { token, seat });
        use_frame(app, false);
        bridge.use_state(&ride_mod(), token)
    }

    #[test]
    fn a_held_press_waits_for_the_mod_to_seat_the_player() {
        use fnv_codemod::phase2d::Phase2dHost;
        use crate::view_ease::ViewEase;
        let (mut app, root, bridge) = held_bike();
        app.init_resource::<ViewEase>();
        let token = HandleToken::new(7).unwrap();
        use_frame(&mut app, false);
        assert_eq!(app.world().resource::<Target>().0.as_ref().unwrap().action, Action::Custom("Ride".into()));
        use_frame(&mut app, true);
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert_eq!(bridge.use_state(&ride_mod(), token), UseState::Pressed);
        assert_eq!(seat_now(&mut app, &bridge, Some(0)), UseState::Seated);
        assert_eq!(app.world().resource::<RideToggle>().mounted_root(), Some(root));
        assert!(app.world().resource::<PlayerSeat>().seated);
        assert!(app.world().resource::<ViewEase>().asked(), "getting on is a move of the view");
        app.insert_resource(ViewEase::default());
        // Already seated: asked again, nothing moves. Activate still gets off.
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Refused);
        assert!(!app.world().resource::<ViewEase>().asked());
        use_frame(&mut app, true);
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert!(app.world().resource::<ViewEase>().asked(), "and so is getting off");
        // A second press while the first waits mounts at once.
        let mut player = app.world_mut().resource_mut::<Player>();
        (player.feet, player.heading, player.pitch) = ([0., -110., 0.], 0., 0.);
        use_frame(&mut app, true);
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        use_frame(&mut app, true);
        assert_eq!(app.world().resource::<RideToggle>().mounted_root(), Some(root));
    }

    #[test]
    fn a_rides_prompt_is_what_its_mod_set() {
        use fnv_codemod::phase2d::{Phase2dCommand, VehicleUsePrompt};
        let (mut app, root) = aimed_owner_bike();
        let bridge = crate::codemod_p2d::Phase2dBridge::new();
        app.world_mut().insert_resource(bridge.clone());
        app.world_mut().entity_mut(root).insert(crate::vehicle_custom::VehicleHandleToken(7));
        let token = HandleToken::new(7).unwrap();
        let set = |prompt| tell_ride(&bridge, Phase2dCommand::SetUsePrompt { token, prompt });
        set(VehicleUsePrompt::None);
        use_frame(&mut app, false);
        assert!(app.world().resource::<Target>().0.is_none());
        use_frame(&mut app, true);
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        set(VehicleUsePrompt::Label("Push".into()));
        use_frame(&mut app, false);
        assert_eq!(app.world().resource::<Target>().0.as_ref().unwrap().action, Action::Custom("Push".into()));
        set(VehicleUsePrompt::Default);
        use_frame(&mut app, true);
        assert_eq!(app.world().resource::<RideToggle>().mounted_root(), Some(root));
    }

    #[test]
    fn leaving_a_guest_world_drops_its_mirrored_rear_seats_once() {
        let mut ride = RideToggle::default();
        let mut world = World::new();
        let a = world.spawn_empty().id();
        let b = world.spawn_empty().id();
        ride.set_coop_guest(true);
        ride.set_pillion(a, Some(42));
        ride.set_pillion(b, Some(FormId::PLAYER_REF.0));
        ride.set_local_pillion(Some(b), None);
        ride.set_coop_guest(true);
        assert_eq!(ride.pillion(a), Some(42));
        ride.set_coop_guest(false);
        assert!(!ride.carries_player());
        for root in [a, b] {
            assert_eq!(ride.pillion(root), None);
            assert_eq!(ride.passenger_generation(root), None);
        }
        ride.set_pillion(a, Some(43));
        ride.set_coop_guest(false);
        assert_eq!(ride.pillion(a), Some(43));
    }

    #[test]
    fn only_a_rider_who_does_not_drive_has_free_hands() {
        let mut ride = RideToggle::default();
        let root = World::new().spawn_empty().id();
        ride.set_local_pillion(Some(root), None);
        ride.set_pillion_driver(Some(42));
        assert!(ride.riding_pillion());
        assert_eq!(ride.pillion_company(), Some((None, Some(42))));
        ride.set_guest_driver_speed(Some(10.0));
        assert_eq!(ride.pillion_company(), None);
        ride.set_guest_driver_speed(None);
        ride.set_local_pillion(None, None);
        assert!(!ride.riding_pillion());
    }

    fn guest_at_bars() -> (App, Entity, crate::codemod_p2d::Phase2dBridge) {
        let (mut app, root, bridge) = held_bike();
        let world = app.world_mut();
        world.insert_resource(crate::coop_downed::CoopSeat { host: true, guest: false });
        world.entity_mut(root).insert(RideOwner(ride_mod()));
        let mut ride = world.resource_mut::<RideToggle>();
        assert!(ride.reserve_driver(root, 42));
        ride.confirm_pillion_drivers(|_, _| Some(7));
        (app, root, bridge)
    }

    #[test]
    fn the_host_asks_for_the_back_explicitly_and_leaves_the_guest_driving() {
        use fnv_codemod::phase2d::Phase2dHost;
        let (mut app, root, bridge) = guest_at_bars();
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Refused);
        app.world_mut().resource_mut::<RideToggle>().set_pillion(root, Some(43));
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Refused);
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        assert_eq!(ride.pillion(root), Some(43));
        ride.set_pillion(root, None);
        ride.confirm_pillion_drivers(|_, _| None);
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Refused);
        app.world_mut().resource_mut::<RideToggle>().confirm_pillion_drivers(|_, _| Some(7));
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Seated);
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.set_coop_guest(false);
        assert!(ride.host_pillion_live() && ride.riding_pillion());
        assert_eq!(ride.pillion(root), Some(FormId::PLAYER_REF.0));
        assert!(ride.mounted_root().is_none() && ride.lamp_driver_root().is_none());
        assert!(bridge.get_ride_state().is_none());
        let guest = bridge.actor_ride(&ride_mod(), 42).unwrap();
        assert!(bridge.actor_ride(&ride_mod(), FormId::PLAYER_REF.0).is_some());
        ride.drive_remote(root, 0.75, 0.5, 0.0, false);
        use_frame(&mut app, true);
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        assert_eq!(ride.take_guest_bike_toggle(), None);
        assert_eq!(ride.pillion(root), None);
        assert_eq!(ride.remote_driver(root), Some(42));
        assert_eq!(ride.remote_bikes[&root].controls.gas, 0.75);
        assert!(!ride.carries_player() && ride.pose().is_none());
        assert_eq!(bridge.actor_ride(&ride_mod(), 42), Some(guest));
        assert!(bridge.actor_ride(&ride_mod(), FormId::PLAYER_REF.0).is_none());
        assert!(app.world().resource::<PlayerSeat>().hold.is_none());
        // Beside the bike and from its own height, not from the seat's.
        let bike = bike_game_pos(app.world(), root);
        let feet = Vec3::from_array(app.world().resource::<Player>().feet);
        assert!((feet.z - bike.z - 24.0).abs() < 0.01, "{feet} beside {bike}");
        assert!((feet.truncate().distance(bike.truncate()) - GET_OFF_SIDE).abs() < 0.01);
    }

    #[test]
    fn a_rider_does_not_hide_their_bike_while_a_seat_is_left() {
        let (mut app, root, _bridge) = guest_at_bars();
        let friend = |form_id| Targeted {
            form_id,
            name: String::new(),
            action: Action::Talk,
            distance: 1.0,
            source: pick::Source::Bounds,
            crime: false,
            empty: false,
            through: None,
        };
        let shown = |app: &mut App, form_id| {
            app.world_mut().resource_mut::<Target>().0 = Some(friend(form_id));
            app.update();
            app.world().resource::<Target>().0.as_ref().unwrap().form_id
        };
        let bike = app.world().resource::<RideToggle>().chassis[&root];
        // At the bars, the back free.
        assert_eq!(shown(&mut app, 42), bike);
        assert!(app.world().resource::<RideToggle>().aimed_past(42) && !app.world().resource::<RideToggle>().aimed_past(43));
        // Somebody who stands in front of it hides it as before.
        assert_eq!(shown(&mut app, 43), 43);
        assert!(!app.world().resource::<RideToggle>().aimed_past(42));
        // Both seats taken: nothing to get on, so the friends keep their own prompt.
        app.world_mut().resource_mut::<RideToggle>().set_pillion(root, Some(43));
        assert_eq!(shown(&mut app, 42), 42);
        assert_eq!(shown(&mut app, 43), 43);
        // Behind, the bars free.
        app.world_mut().resource_mut::<RideToggle>().clear_remote_drivers();
        assert_eq!(shown(&mut app, 43), bike);
        // On a guest the driver is the one the host names.
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.set_pillion(root, None);
        ride.set_driver_elsewhere(root, Some(44));
        assert_eq!(shown(&mut app, 44), bike);
        app.world_mut().resource_mut::<RideToggle>().clear_drivers_elsewhere();
        assert_eq!(shown(&mut app, 44), 44);
    }

    #[test]
    fn nobody_steps_off_from_behind_above_a_walking_pace() {
        // The host behind a guest. In the game's order: the seat takes the bike's speed
        // (`sync_seat`) before the press is read.
        let (mut app, root, bridge) = guest_at_bars();
        app.configure_sets(Update, (PlaySet::Input, PlaySet::Activation).chain());
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Seated);
        for (speed, stays) in [(STEP_OFF_SPEED + 1.0, true), (STEP_OFF_SPEED - 1.0, false)] {
            app.world_mut().resource_mut::<RideToggle>().remote_bikes.get_mut(&root).unwrap().speed = speed;
            use_frame(&mut app, true);
            assert_eq!(app.world().resource::<RideToggle>().host_pillion_root().is_some(), stays, "{speed}");
        }
        // A guest behind the host or another guest. One at the bars brakes as before.
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        ride.set_coop_guest(true);
        ride.set_local_pillion(Some(root), None);
        for (speed, off) in [(STEP_OFF_SPEED + 1.0, None), (STEP_OFF_SPEED - 1.0, Some(root))] {
            app.world_mut().resource_mut::<PlayerSeat>().speed = speed;
            use_frame(&mut app, true);
            assert_eq!(app.world_mut().resource_mut::<RideToggle>().take_guest_bike_toggle(), off, "{speed}");
        }
    }

    #[test]
    fn the_host_thrown_off_the_back_falls_from_the_seat() {
        let (mut app, root, bridge) = guest_at_bars();
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Seated);
        let world = app.world_mut();
        let sat = world.resource::<RideToggle>().pose().unwrap();
        let feet = world.resource::<Player>().feet;
        assert!(!world.resource::<RideToggle>().host_pillion_thrown(root));
        // The crash took the driver away. The seat holds until the fall starts.
        let mut ride = world.resource_mut::<RideToggle>();
        ride.remote_bikes.remove(&root);
        ride.host_pillion.as_mut().unwrap().thrown = true;
        world.run_system_cached(sync_seat).unwrap();
        assert!(world.resource::<RideToggle>().host_pillion_thrown(root));
        assert!(world.resource::<PlayerSeat>().hold.is_some());
        let mut seat = world.remove_resource::<PlayerSeat>().unwrap();
        let mut ride = world.resource_mut::<RideToggle>();
        let pose = ride.fall_off_host_pillion(Some(&mut seat), None, Some(&bridge)).unwrap();
        assert_eq!(pose.rider, sat.rider);
        assert!(!ride.carries_player() && ride.pillion(root).is_none() && !ride.host_pillion_thrown(root));
        assert!(seat.hold.is_none() && !seat.seated && !seat.game);
        assert_eq!(world.resource::<Player>().feet, feet, "not put beside the bike");
    }

    #[test]
    fn the_hosts_eye_and_free_look_follow_the_rear_marker() {
        let (mut app, root, bridge) = guest_at_bars();
        let local = Vec3::new(-0.5, 0.75, 0.0);
        let rear = app.world_mut().spawn((Transform::from_translation(local), ChildOf(root))).id();
        app.world_mut().get_mut::<RideMesh>(root).unwrap().seat_rear = Some(rear);
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Seated);
        let world = app.world_mut();
        let before = world.resource::<RideToggle>().pose().unwrap();
        world.resource_mut::<Player>().heading = before.heading + 0.3;
        let mut tf = world.get_mut::<Transform>(root).unwrap();
        tf.translation.x += 120.0;
        tf.rotation = bike_rotation(0.6, 0.1, 0.2);
        let back = Vec3::from_array(space::to_game(tf.transform_point(local)));
        // A script that locks the controls does not drop a passenger on the road.
        world.insert_resource(ControlLocks { movement: true, ..default() });
        world.run_system_cached(sync_seat).unwrap();
        let pose = world.resource::<RideToggle>().pose().unwrap();
        assert!(pose.rider.distance(back) < 0.001);
        assert_eq!(world.resource::<PlayerSeat>().hold, Some(back.to_array()));
        let player = world.remove_resource::<Player>().unwrap();
        assert!(wrap_angle(player.heading - pose.heading - 0.3).abs() < 0.001);
        let mut ride = world.resource_mut::<RideToggle>();
        let mut view = Transform::default();
        let mut phys = PhysState::default();
        ride.camera(&mut phys, &player, false, 0.016, &mut view, None);
        assert_eq!(view.translation, space::to_bevy(pose.eye.to_array()));
        ride.camera(&mut phys, &player, true, 0.016, &mut view, None);
        let target = space::to_bevy(pose.eye.to_array()) - view.translation;
        assert!(target.length() > MIN_ARM && view.forward().dot(target.normalize()) > 0.999);
    }

    #[test]
    fn a_mod_cannot_seat_the_player_where_activate_could_not() {
        let (mut app, root, bridge) = held_bike();
        // The rear needs a confirmed guest. A guest at the bars keeps them.
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Refused);
        assert!(app.world_mut().resource_mut::<RideToggle>().reserve_driver(root, 42));
        assert_eq!(seat_now(&mut app, &bridge, Some(0)), UseState::Refused);
        app.world_mut().resource_mut::<RideToggle>().remote_bikes.clear();
        app.world_mut().resource_mut::<Player>().feet = [0., -SEAT_REACH - 5., 0.];
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Refused);
        app.world_mut().resource_mut::<Player>().feet = [0., -110., 0.];
        app.world_mut().resource_mut::<PlayerSeat>().hold = Some([0., -110., 0.]);
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Refused);
        *app.world_mut().resource_mut::<PlayerSeat>() = PlayerSeat::default();
        *app.world_mut().get_mut::<Visibility>(root).unwrap() = Visibility::Hidden;
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Refused);
        *app.world_mut().get_mut::<Visibility>(root).unwrap() = Visibility::Inherited;
        app.world_mut().insert_resource(ScriptState::over_no_plugins());
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.kill(FormId::PLAYER_REF, None);
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Refused);
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
    }

    #[test]
    fn the_rear_does_not_survive_a_new_driver_mesh_world_or_role() {
        for cause in ["leave", "replacement", "disconnect", "wreck", "down", "hidden", "handle", "marker", "role", "death", "travel", "load"] {
            let (mut app, root, bridge) = guest_at_bars();
            assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Seated);
            let world = app.world_mut();
            let mut ride = world.resource_mut::<RideToggle>();
            match cause {
                "leave" => ride.release_driver(root),
                "replacement" => {
                    ride.release_driver(root);
                    assert!(ride.reserve_driver(root, 42));
                    ride.confirm_pillion_drivers(|_, _| Some(7));
                }
                "disconnect" => ride.release_guest_rider([42, 43]),
                "wreck" => ride.set_pillion(root, None),
                "down" => ride.confirm_pillion_drivers(|_, _| None),
                "hidden" => *world.get_mut::<Visibility>(root).unwrap() = Visibility::Hidden,
                "handle" => world.get_mut::<crate::vehicle_custom::VehicleHandleToken>(root).unwrap().0 = 8,
                "marker" => world.get_mut::<RideMesh>(root).unwrap().seat_rear = Some(root),
                "role" => world.resource_mut::<crate::coop_downed::CoopSeat>().host = false,
                "death" => {
                    world.insert_resource(ScriptState::over_no_plugins());
                    world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.kill(FormId::PLAYER_REF, None);
                }
                "travel" => {
                    world.resource_mut::<PlayerSeat>().moved_away = true;
                    world.resource_mut::<Player>().feet = [77.0; 3];
                }
                "load" => {
                    world.insert_resource(ScriptState::over_no_plugins());
                    world.resource_mut::<Player>().feet = [88.0; 3];
                    crate::save::restore_engine_for_test(world);
                    assert_eq!(world.resource::<Player>().feet, [88.0; 3]);
                    // The load takes the host's own seat only.
                    assert_eq!(world.resource::<RideToggle>().remote_driver(root), Some(42));
                }
                _ => unreachable!(),
            }
            world.run_system_cached(sync_seat).unwrap();
            if cause == "travel" {
                assert_eq!(world.resource::<Player>().feet, [77.0; 3]);
            }
            let ride = world.resource::<RideToggle>();
            assert!(!ride.carries_player() && ride.pose().is_none(), "{cause}");
            assert_eq!(ride.pillion(root), None, "{cause}");
            assert_eq!(ride.passenger_generation(root), None, "{cause}");
            assert!(world.resource::<Player>().body_eye.is_none(), "{cause}");
            let seat = world.resource::<PlayerSeat>();
            assert!(seat.hold.is_none() && !seat.seated && !seat.game && !seat.leave, "{cause}");
        }
    }

    #[test]
    fn a_guests_mod_asks_the_host_for_the_seat() {
        let (mut app, root, bridge) = held_bike();
        app.world_mut().resource_mut::<RideToggle>().set_coop_guest(true);
        use_frame(&mut app, true);
        assert_eq!(app.world_mut().resource_mut::<RideToggle>().take_guest_bike_toggle(), None);
        assert_eq!(seat_now(&mut app, &bridge, None), UseState::Asked);
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        assert_eq!(ride.take_guest_bike_toggle(), Some(root));
        assert!(ride.mounted.is_none());
        // Someone is on the back already.
        ride.set_pillion(root, Some(42));
        assert_eq!(seat_now(&mut app, &bridge, Some(1)), UseState::Refused);
        assert_eq!(app.world_mut().resource_mut::<RideToggle>().take_guest_bike_toggle(), None);
    }

    #[test]
    fn guest_beside_bike_gets_prompt_and_requests_host_seat() {
        let (mut app, root) = aimed_owner_bike();
        app.world_mut().resource_mut::<Player>().feet = [70., 0., 0.];
        app.update();
        assert!(app.world().resource::<Target>().0.is_none());

        app.world_mut().resource_mut::<RideToggle>().set_coop_guest(true);
        app.update();
        let w = app.world_mut();
        let hit = w.resource::<Target>().0.as_ref().unwrap();
        assert_eq!(hit.form_id, w.resource::<RideToggle>().chassis[&root]);
        assert_eq!(hit.action, Action::Custom("Ride / Pillion".into()));
        let mut door = hit.clone();
        door.form_id = 501;
        door.action = Action::Open;
        w.resource_mut::<Target>().0 = Some(door.clone());
        app.update();
        assert_eq!(app.world().resource::<Target>().0.as_ref(), Some(&door));

        // Simulate find_target clearing the previous frame's prompt.
        let w = app.world_mut();
        w.resource_mut::<Target>().0 = None;
        w.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
        app.update();
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        assert_eq!(ride.take_guest_bike_toggle(), Some(root));
        assert!(ride.mounted.is_none());
    }

    #[test]
    fn a_gate_hold_brakes_once_and_finishes_with_the_gate_in_focus() {
        use crate::codemod_p2d::doors::tests::{gate_input, mounted_target};
        let (mut app, root) = aimed_owner_bike();
        use_frame(&mut app, true);
        app.world_mut().resource_mut::<RideToggle>().mounted.as_mut().unwrap().speed = 700.0;
        let gate = mounted_target(42);
        app.world_mut().insert_resource(gate.clone());
        gate_input(&gate, true, true, 0.01);
        use_frame(&mut app, true);
        assert!(!app.world().resource::<RideToggle>().leaving, "the gate owns the tap");
        gate_input(&gate, false, true, crate::activate::HOLD_ACTIVATE);
        use_frame(&mut app, false);
        let ride = app.world().resource::<RideToggle>();
        assert!(ride.leaving && ride.mounted_root() == Some(root));
        gate_input(&gate, false, true, 0.01);
        use_frame(&mut app, false);
        let ride = app.world().resource::<RideToggle>();
        assert!(ride.leaving && ride.is_braking());
        app.world_mut().resource_mut::<RideToggle>().mounted.as_mut().unwrap().speed = 0.0;
        use_frame(&mut app, false);
        assert!(gate.reserve_activate());
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
    }

    #[test]
    fn a_rolling_bike_stops_before_its_driver_gets_off() {
        let mut ride = RideToggle::default();
        assert!(ride.gets_off(true, false), "a standing bike is left at once");
        assert!(!ride.gets_off(false, false) && !ride.gets_off(false, true));
        assert!(!ride.gets_off(true, true) && ride.leaving);
        assert!(!ride.gets_off(false, true) && ride.leaving);
        assert!(ride.gets_off(false, false) && !ride.leaving, "once it stands");
        assert!(!ride.gets_off(true, true) && ride.gets_off(true, true), "a second press does not wait");
        let held = RideControls { gas: 1.0, steer: 0.4, ..default() };
        let c = held.to_a_stop(700.0);
        assert!(c.gas == 0.0 && c.brake > 0.0 && c.brake < STOPPIE_HARD_BRAKE && c.steer == 0.4);
        let c = held.to_a_stop(-100.0);
        assert!(c.gas > 0.0 && c.brake == 0.0);
        let c = held.to_a_stop(0.0);
        assert!(c.gas == 0.0 && c.brake == 0.0);
    }

    #[test]
    fn a_player_on_top_of_a_bike_still_picks_it() {
        let (mut app, root) = aimed_owner_bike();
        let w = app.world_mut();
        let at = space::to_game(w.get::<Transform>(root).unwrap().translation);
        // Looks level over it: from the ground beside it nothing is picked, on it the bike is.
        w.resource_mut::<Player>().heading = std::f32::consts::PI;
        w.resource_mut::<Player>().feet = [at[0], at[1] - 60.0, at[2]];
        app.update();
        assert!(app.world().resource::<Target>().0.is_none());
        app.world_mut().resource_mut::<Player>().feet = [at[0], at[1], at[2] + 66.0];
        app.update();
        let w = app.world();
        assert_eq!(w.resource::<Target>().0.as_ref().unwrap().form_id, w.resource::<RideToggle>().chassis[&root]);
    }

    #[test]
    fn guest_proximity_respects_reach_visibility_and_walls() {
        let (mut app, root) = aimed_owner_bike();
        let w = app.world_mut();
        w.resource_mut::<RideToggle>().set_coop_guest(true);
        w.resource_mut::<Player>().feet = [pick::REACH + 1., 0., 0.];
        app.update();
        assert!(app.world().resource::<Target>().0.is_none());
        let w = app.world_mut();
        w.resource_mut::<Player>().feet = [70., 0., 0.];
        *w.get_mut::<Visibility>(root).unwrap() = Visibility::Hidden;
        app.update();
        assert!(app.world().resource::<Target>().0.is_none());
        let w = app.world_mut();
        *w.get_mut::<Visibility>(root).unwrap() = Visibility::Inherited;
        assert!(w.resource_mut::<PhysState>().world.add_static_box(
            501, [35., 0., 40.], [2., 40., 40.]
        ));
        app.update();
        assert!(app.world().resource::<Target>().0.is_none());
    }

    #[test]
    fn owner_drive_activate_after_spawn() {
        let (mut app, root) = aimed_owner_bike();
        let w = app.world_mut();
        assert!(w.resource_mut::<PhysState>().world.add_static_box(
            501,
            [0., -60., 40.],
            [40., 2., 40.]
        ));
        w.resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyE);
        app.update();
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        app.world_mut()
            .resource_mut::<PhysState>()
            .world
            .remove_ref(501);
        // This minimal app keeps the E edge until input is explicitly cleared.
        app.update();
        assert_eq!(
            app.world()
                .resource::<RideToggle>()
                .mounted
                .as_ref()
                .map(|m| m.root),
            Some(root)
        );
    }

    #[test]
    fn owner_drive_parked_controller_contact() {
        let (mut app, root) = owner_drive_scene();
        let w = app.world_mut();
        settle_owner_bike(w);
        let id = w.resource::<RideToggle>().chassis[&root];
        let mut p = w.resource_mut::<PhysState>();
        let params = fnv_phys::CharacterParams::default();
        // The parked bike leans onto its stand, so probe both flanks: the controller
        // must touch the chassis on at least the side it leans toward.
        let reach = params.radius + CHASSIS_BOXES[0].1[1] - 0.5;
        let mut touched = false;
        for (slot, x) in [(0, reach), (1, -reach)] {
            let c = p.world.add_character(slot, params, [x, 0., 0.]);
            let _ = p.world.queries_no_hitvol();
            p.world.visit_character_contacts(
                &c,
                |owner| owner.key() == fnv_phys::Key::Ref(id),
                |_, _| touched = true,
            );
        }
        assert!(touched);
    }

    #[test]
    fn parked_chassis_contacts_only_unmounted_controller() {
        let mut p = PhysState::default();
        let id = RIDE_IDS.start;
        let params = fnv_phys::CharacterParams::default();
        let feet = [0.0, HALF[1] + params.radius - 0.5, 0.0];
        let mut c = p.world.add_character(0, params, feet);
        assert!(p.world.add_kinematic_box(id, [0.0, 0.0, HALF[2]], HALF));
        assert!(!p.world.add_kinematic_box(id, [1000.0; 3], HALF));
        let _ = p.world.queries_no_hitvol();
        let key = fnv_phys::Key::Ref(id);
        for carrier in [None, Some(key), None] {
            c.carrier = carrier;
            let mut touched = false;
            p.world
                .visit_character_contacts(&c, |owner| owner.key() == key, |_, _| touched = true);
            assert_eq!(touched, carrier.is_none());
        }
    }

    #[test]
    fn camera_is_quiet_at_rest_and_landing_decays() {
        let mut motion = CameraMotion::default();
        assert_eq!(motion.pitch(0.0, 0.02), 0.0);
        assert!(motion.pitch(1.0, 0.01).abs() > 0.0);
        motion.land(-LAND_SPEED);
        assert!(motion.pitch(0.0, 0.05) < -0.5 * LAND_KICK);
        assert!(motion.pitch(0.0, 1.0).abs() < 0.0001);
        let mut ride = RideToggle::default();
        let mut p = Projection::Perspective(default());
        if let Projection::Perspective(lens) = &mut p {
            ride.fov = Some((lens.fov, lens.fov + FOV_GAIN));
            lens.fov += FOV_GAIN;
        }
        ride.restore_fov(Some(&mut p));
        assert!(
            matches!(p,Projection::Perspective(lens) if lens.fov == PerspectiveProjection::default().fov)
        );
    }

    fn parked_orbit(offset: f32) -> CameraOrbit {
        CameraOrbit {
            at: Vec3::Z * 94.0,
            center: Vec3::Z * HALF[2],
            yaw: 0.0,
            offset,
            distance: 280.0,
        }
    }

    #[test]
    fn chase_clips_to_wall_but_ignores_own_chassis() {
        let mut p = PhysState::default();
        let id = RIDE_IDS.start;
        let mut orbit = parked_orbit(0.0);
        // Start inside the excluded proxy to exercise the filter.
        orbit.at = orbit.center;
        assert!(p.world.add_kinematic_box(id, orbit.center.to_array(), HALF));
        assert!(p
            .world
            .add_static_box(500, [-145.0, 0.0, 75.0], [5.0, 50.0, 75.0]));
        let mut chase = Chase::default();
        let eye = chase.clip_camera(&mut p, Some(id), &orbit, 0.016);
        assert!((121.0..=128.1).contains(&-eye.x));
        orbit.offset = std::f32::consts::PI;
        let clear = chase.clip_camera(&mut p, Some(id), &orbit, 0.016);
        assert!(clear.x > -eye.x && clear.x < 280.0);
    }

    #[test]
    fn half_metre_side_wall_keeps_rider_in_view() {
        let mut p = PhysState::default();
        let orbit = parked_orbit(FRAC_PI_2);
        let id = RIDE_IDS.start;
        assert!(p.world.add_kinematic_box(id, orbit.center.to_array(), HALF));
        assert!(p
            .world
            .add_static_box(500, [0.0, -40.0, 150.0], [500.0, 5.0, 300.0]));
        let mut chase = Chase::default();
        for _ in 0..30 {
            let eye = chase.clip_camera(&mut p, Some(id), &orbit, 0.016);
            assert!(eye.distance(orbit.at) >= MIN_ARM - 0.001);
            assert!((eye - orbit.center)
                .abs()
                .cmpgt(Vec3::from_array(HALF) + Vec3::splat(10.0))
                .any());
            assert!(eye.y > -25.0 && eye.x < 0.0);
            let mut view = Transform::default();
            orbit.aim(eye, &mut view);
            let rider = space::to_bevy(orbit.at.to_array()) - view.translation;
            assert!((view.rotation * Vec3::NEG_Z).dot(rider.normalize()) > 0.999);
        }
    }

    #[test]
    fn low_wall_lifts_before_swinging_and_eases_back() {
        let mut p = PhysState::default();
        let orbit = parked_orbit(FRAC_PI_2);
        assert!(p
            .world
            .add_static_box(500, [0.0, -65.0, 56.0], [200.0, 5.0, 56.0]));
        let mut chase = Chase::default();
        let eye = chase.clip_camera(&mut p, None, &orbit, 0.016);
        assert!(eye.x.abs() < 0.001 && eye.y < -270.0);
        assert!(chase.lift > 0.0 && chase.lift <= MAX_LIFT);
        let lower = chase.clip_camera(&mut PhysState::default(), None, &orbit, 0.016);
        assert!(lower.z < eye.z && lower.z > orbit.at.z + 77.0);
    }

    #[test]
    fn side_camera_catches_off_axis_corner_without_switching_sides() {
        let mut p = PhysState::default();
        let orbit = parked_orbit(FRAC_PI_2);
        // A center ray misses the box by five units.
        assert!(p
            .world
            .add_static_box(500, [10.0, -145.0, 130.0], [5.0, 5.0, 50.0]));
        let mut chase = Chase::default();
        for _ in 0..30 {
            let offset = chase.clip_camera(&mut p, None, &orbit, 0.016) - orbit.at;
            assert!((-135.0..-120.0).contains(&offset.y));
            assert!(offset.x.abs() < 0.001);
        }
    }

    #[test]
    fn camera_passes_layers_ignored_by_third_person() {
        let mut p = PhysState::default();
        assert!(p
            .world
            .add_static_box(500, [50.0, 0.0, 100.0], [1.0, 50.0, 50.0]));
        let orbit = parked_orbit(std::f32::consts::PI);
        for layer in [
            fnv_phys::layers::ACTOR_ZONE,
            fnv_phys::layers::NON_COLLIDABLE,
        ] {
            assert!(p.world.set_script_layer(500, 0, layer));
            let eye = Chase::default().clip_camera(&mut p, None, &orbit, 0.016);
            assert!((eye.x - 280.0).abs() < 0.001);
        }
    }

    #[test]
    fn braking_dives_and_acceleration_squats() {
        // Hard acceleration from rest lifts the nose and loads the rear suspension.
        let mut s = Suspension::default();
        let mut z = 0.0;
        let mut v = 0.0;
        for _ in 0..18 {
            s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    gas: 1.0,
                    speed: v,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.7,
                1.0 / 60.0,
            );
            v = next_speed(v, 1.0, 0.0, false, MAX_SPEED, 1.0 / 60.0);
        }
        assert!(s.pitch.to_degrees() > 1.5, "pitch={}", s.pitch.to_degrees());
        assert!(s.comp[0] < SAG[0]);
        assert!(s.comp[1] > SAG[1]);

        // Hard braking at speed dives the nose and loads the front suspension.
        let mut s = Suspension::default();
        let mut z = 0.0;
        let mut v = 600.0;
        for _ in 0..18 {
            s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    brake: 1.0,
                    speed: v,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.7,
                1.0 / 60.0,
            );
            v = next_speed(v, 0.0, 1.0, false, MAX_SPEED, 1.0 / 60.0);
        }
        assert!(s.pitch.to_degrees() < -1.5, "pitch={}", s.pitch.to_degrees());
        assert!(s.comp[0] > SAG[0]);
        assert!(s.comp[1] < SAG[1]);
    }

    #[test]
    fn a_seated_body_gives_to_braking_and_turns_without_a_step() {
        let mut sway = SeatSway::default();
        let (mut last, mut t, mut frame) = (Vec2::ZERO, 0.0_f32, 0);
        // A steady cruise, then braking at 0.6 g, in frames of 7, 16 and 33 ms.
        let mut run = |sway: &mut SeatSway, secs: f32, at: &dyn Fn(f32) -> (Vec3, Quat)| {
            let start = t;
            while t - start < secs {
                let dt = [0.007, 0.016, 0.033][frame % 3];
                (frame, t) = (frame + 1, t + dt);
                let (velocity, body) = at(t - start);
                let now = sway.step(velocity, body, dt);
                assert!((now - last).abs().max_element() < 1.5_f32.to_radians(), "a step of {:?}", now - last);
                last = now;
            }
            last
        };
        let cruise = run(&mut sway, 1.0, &|_| (Vec3::new(0.0, 900.0, 0.0), Quat::IDENTITY));
        assert!(cruise.length() < 1e-4, "boarding a moving car throws nobody: {cruise:?}");
        let braking = run(&mut sway, 1.5, &|s| (Vec3::new(0.0, 900.0 - 0.6 * 686.7 * s, 0.0), Quat::IDENTITY));
        assert!(braking.y > 5.0_f32.to_radians() && braking.x.abs() < 1e-4, "{braking:?}");
        let rest = run(&mut sway, 3.0, &|_| (Vec3::new(0.0, 900.0 - 0.6 * 686.7 * 1.5, 0.0), Quat::IDENTITY));
        assert!(rest.length() < 0.5_f32.to_radians(), "{rest:?}");
        // A turn to the right: the body goes out to the left.
        let turning = run(&mut sway, 2.0, &|s| {
            let heading = 0.5 * s;
            (Vec3::new(heading.sin(), heading.cos(), 0.0) * 900.0, Quat::from_rotation_z(-heading))
        });
        assert!(turning.x < -2.0_f32.to_radians(), "{turning:?}");
    }

    #[test]
    fn suspension_settles_on_flat_and_grade() {
        for degrees in [0_f32, 15.0, -15.0] {
            let mut s = Suspension::default();
            let mut z = 1.5;
            for _ in 0..240 {
                let rise = AXLE_OFFSET * s.pitch.cos() * degrees.to_radians().tan();
                s.step(&mut z, [Some(rise), Some(-rise)], 0.0, 686.7, 1.0 / 60.0);
            }
            assert!((s.pitch.to_degrees() - degrees).abs() < 0.1);
            assert!(s.comp.iter().all(|&c| c > 0.0));
            if degrees == 0.0 {
                assert!(z.abs() < 0.01);
                for i in 0..2 {
                    assert!((s.comp[i] - SAG[i]).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn a_bike_settles_back_on_a_steep_climb_after_a_hop() {
        let slope = 29_f32.to_radians().tan();
        let (speed, dt) = (1400.0_f32, 1.0 / 60.0);
        let mut s = Suspension { comp: SAG, ..default() };
        s.feel.rough_absorption = 0.7;
        let (mut x, mut z) = (0.0_f32, 0.0_f32);
        for step in 0..600 {
            x += speed * dt;
            let dx = s.half_wheelbase_u() * s.pitch.cos();
            let road = [Some((x + dx) * slope), Some((x - dx) * slope)];
            let input = PitchInput { speed, top_speed: 1960.0, ..default() };
            if step == 200 {
                z += 60.0;
            }
            s.step_with_pitch(&mut z, road, input, 686.0, dt);
            if step >= 400 {
                assert!(!s.airborne(), "{step}");
                assert!((z - x * slope).abs() < 2.0, "{step}: {}", z - x * slope);
            }
        }
    }

    #[test]
    fn ledge_droops_falls_and_lands_within_travel() {
        let mut s = Suspension::default();
        let mut z = 140.0;
        let dt = 1.0 / 60.0;
        for _ in 0..10 {
            s.step(&mut z, [None, Some(140.0)], 0.0, 686.7, dt);
            assert_eq!(s.comp[0], 0.0);
            assert!(s.comp[1] > 0.0);
        }
        let v = s.vz;
        s.step(&mut z, [None; 2], 0.0, 686.7, dt);
        assert!(s.airborne());
        assert!((s.vz - v + 686.7 * AIR_GRAVITY_SCALE * dt).abs() < 0.001);
        let mut landed = false;
        for frame in 0..240 {
            let before = z;
            s.step(&mut z, [Some(0.0); 2], 0.0, 686.7, dt);
            assert!(before - z <= STEP_HEIGHT + 0.001);
            if frame < 24 {
                assert!(s.airborne());
            }
            for i in 0..2 {
                let rise = AXLE_OFFSET * s.pitch.sin();
                let contact =
                    z + if i == 0 { rise } else { -rise } + (s.comp[i] - SAG[i]) * s.pitch.cos();
                assert!(contact >= -0.001);
                assert!((0.0..=TRAVEL[i]).contains(&s.comp[i]));
                landed |= s.comp[i] > SAG[i] + 1.0;
            }
        }
        assert!(landed && z.abs() < 0.01 && s.vz.abs() < 0.01);
    }

    #[test]
    fn free_fall_drop_is_bounded_and_controls_have_no_traction() {
        let mut s = Suspension {
            vz: -2000.0,
            ..Suspension::default()
        };
        let mut z = 90.0;
        s.step(&mut z, [None; 2], 0.0, 686.7, MAX_DT);
        assert_eq!(z, 90.0 - STEP_HEIGHT);
        for (gas, brake) in [(0.0, 1.0), (0.0, 0.0), (1.0, 0.0)] {
            let (travel, turn) = airborne_motion(
                300.0,
                RideControls {
                    gas,
                    brake,
                    steer: 1.0,
                    weight_shift: 0.0,
                    handbrake: false,
                },
                MAX_SPEED,
                MAX_DT,
            );
            assert_eq!(travel, 300.0 * MAX_DT);
            assert!(turn > 0.0 && turn < turn_rate(300.0, MAX_SPEED) * MAX_DT);
        }
    }

    #[test]
    fn terrain_grade_is_decided_at_the_axles_after_the_box_sweep() {
        for degrees in [20_f32, 70.0] {
            let mut phys = PhysState::default();
            let grade = degrees.to_radians().tan();
            let heights: Vec<_> = (0..33 * 33)
                .map(|i| ((i % 33) as f32 * 128.0 - 512.0).max(0.0) * grade)
                .collect();
            phys.world.add_terrain((0, 0), &heights);
            // Front tyre starts at the foot of the ramp.
            let start = Vec3::new(512.0 - AXLE_OFFSET, 550.0, 0.0);
            let mut pos = start + Vec3::X * 35.0;
            let (mut yaw, mut speed) = (0.0, MAX_SPEED);
            let sweep = constrain(
                &mut phys,
                (start, yaw),
                &mut pos,
                &mut yaw,
                &mut speed,
                None,
                &mut 0.0,
            );
            assert!(matches!(sweep, Sweep::Clear(_)), "{sweep:?}");
            let road = axle_road(&mut phys, pos, yaw, 0.0, AXLE_OFFSET, None);
            let moved = passable(start, &mut pos, yaw, 0.0, AXLE_OFFSET, road);
            if degrees == 20.0 {
                assert!(moved);
                assert!((road[0].unwrap() - 35.0 * grade).abs() < 0.01);
            } else {
                assert!(!moved);
                assert_eq!(pos, start);
            }
        }
    }

    #[test]
    fn a_climbing_bike_passes_the_buried_joints_of_a_steep_static_road() {
        let joint = 100.0;
        // Riding, and just down from a small hop, where the higher clearance is still not enough
        // for a level box on a steeper road.
        for (degrees, clearance) in [(25_f32, STEP_HEIGHT), (29.0, LANDING_CLEARANCE)] {
            let grade = degrees.to_radians();
            let surface = joint * grade.tan();
            // `top` is the upright face's top above (or under) the road at the joint.
            for (top, climbing, blocked) in
                [(-2.0, 0.0, true), (-2.0, grade, false), (90.0, grade, true)]
            {
                let mut phys = PhysState::default();
                let rise = 300.0 * grade.tan();
                assert!(phys.world.add_static_trimesh(
                    502,
                    &[[-300.0, -400.0, -rise], [300.0, -400.0, rise], [0.0, 400.0, 0.0]],
                    &[[0, 1, 2]]
                ));
                assert!(phys.world.add_static_box(
                    503,
                    [joint + 2.0, 0.0, surface + top - 60.0],
                    [2.0, 100.0, 60.0]
                ));
                // Long enough for the tilted box, whose front sits further back, to reach the face.
                // Forwards up the road, then backing up it, facing down.
                for (facing, way) in [(0.0, 1.0), (std::f32::consts::PI, -1.0)] {
                    let (mut pos, mut yaw, mut speed) = (Vec3::X * 60.0, facing, MAX_SPEED * way);
                    let sweep = constrain_with_pillion(
                        &mut phys,
                        (Vec3::ZERO, facing),
                        &mut pos,
                        &mut yaw,
                        &mut speed,
                        ([None, None], 0, clearance, climbing * way),
                        &mut 0.0,
                    );
                    assert_eq!(matches!(sweep, Sweep::Hit(..)), blocked, "{degrees} {top} {climbing} {way}: {sweep:?}");
                }
            }
        }
    }

    #[test]
    fn a_bike_wedged_under_something_backs_out_but_not_through_a_wall() {
        // Sloped like the underside of a trailer across a climb, and low enough to be in the box.
        let roof = |x: f32| 90.0 + 0.34 * x;
        for (wall, blocked) in [(false, false), (true, true)] {
            let mut phys = PhysState::default();
            assert!(phys.world.add_static_trimesh(
                504,
                &[[-300.0, -100.0, roof(-300.0)], [300.0, -100.0, roof(300.0)], [0.0, 100.0, roof(0.0)]],
                // Wound to face down, as an underside does.
                &[[0, 2, 1]]
            ));
            if wall {
                assert!(phys.world.add_static_box(505, [-84.0, 0.0, 30.0], [2.0, 100.0, 30.0]));
            }
            let (mut pos, mut yaw, mut speed) = (Vec3::X * -2.0, 0.0, -70.0);
            let sweep =
                constrain(&mut phys, (Vec3::ZERO, 0.0), &mut pos, &mut yaw, &mut speed, None, &mut 0.0);
            assert_eq!(matches!(sweep, Sweep::Hit(..)), blocked, "{wall}: {sweep:?}");
        }
    }

    #[test]
    fn uphill_contact_does_not_mask_a_vertical_wall() {
        let mut phys = PhysState::default();
        let rise = 300.0 * 20_f32.to_radians().tan();
        assert!(phys.world.add_static_trimesh(
            502,
            &[
                [-300.0, -400.0, -rise],
                [300.0, -400.0, rise],
                [0.0, 400.0, 0.0],
            ],
            &[[0, 1, 2]]
        ));
        // The nose already intersects the slope above the step clearance.
        let (mut pos, mut yaw, mut speed) = (Vec3::X * 35.0, 0.0, MAX_SPEED);
        assert!(matches!(
            constrain(
                &mut phys,
                (Vec3::ZERO, 0.0),
                &mut pos,
                &mut yaw,
                &mut speed,
                None,
                &mut 0.0,
            ),
            Sweep::Clear(_)
        ));
        assert_eq!(speed, MAX_SPEED);
        assert!(phys
            .world
            .add_static_box(503, [102.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        constrain(
            &mut phys,
            (Vec3::ZERO, 0.0),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert!((pos.x - 18.5).abs() < 0.1);
        assert!((speed + 105.0).abs() < 0.1);
    }

    #[test]
    fn small_lip_clears_the_chassis() {
        let mut phys = PhysState::default();
        assert!(phys
            .world
            .add_static_box(504, [100.0, 0.0, 12.0], [10.0, 100.0, 12.0]));
        let (mut pos, mut yaw, mut speed) = (Vec3::X * 35.0, 0.0, MAX_SPEED);
        constrain(
            &mut phys,
            (Vec3::ZERO, 0.0),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert_eq!(pos.x, 35.0);
        assert_eq!(speed, MAX_SPEED);
    }

    #[test]
    fn creep_turn_clears_a_flush_nose_in_both_directions() {
        let mut phys = PhysState::default();
        assert!(phys
            .world
            .add_static_box(505, [HALF[0] + 2.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        for steer in [-1.0, 1.0] {
            let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
            Bank::default().integrate_scaled(
                686.0,
                &mut pos,
                &mut yaw,
                &mut speed,
                RideStep::new(
                    RideControls {
                        gas: 1.0,
                        steer,
                        ..default()
                    },
                    false,
                    false,
                    MAX_SPEED,
                    MAX_DT,
                ),
            );
            constrain(
                &mut phys,
                (Vec3::ZERO, 0.0),
                &mut pos,
                &mut yaw,
                &mut speed,
                None,
                &mut 0.0,
            );
            assert!(yaw * steer > 0.0);
            let nose = pos.x + HALF[0] * yaw.cos() + HALF[1] * yaw.sin().abs();
            assert!(nose <= HALF[0] + 0.01, "{nose}");
        }
    }

    #[test]
    fn wheel_rays_keep_front_and_rear_hit_points_separate() {
        let mut phys = PhysState::default();
        assert!(phys.world.add_static_box(500, [0.0, 0.0, -5.0], [500.0, 500.0, 5.0]));
        let (_, _, hits) = axle_road_with_normal(&mut phys, Vec3::ZERO, 0.0, 0.0, AXLE_OFFSET, None);
        for (hit, x) in hits.into_iter().zip([AXLE_OFFSET, -AXLE_OFFSET]) {
            let hit = hit.unwrap();
            assert!((hit.point[0] - x).abs() < 0.01);
            assert!(hit.point[2].abs() < 0.01);
            assert_eq!(phys.world.wheel_material(&hit).1.as_str(), "road");
        }
    }

    #[test]
    fn flat_ground_under_the_wheels_does_not_block() {
        for road_z in [0.0, 20.0] {
            let mut phys = PhysState::default();
            assert!(phys
                .world
                .add_static_box(500, [0.0, 0.0, road_z - 5.0], [500.0, 500.0, 5.0]));
            let (mut pos, mut yaw, mut speed) = (Vec3::X * 0.25, 0.0, 15.0);
            let result = constrain(
                &mut phys,
                (Vec3::ZERO, 0.0),
                &mut pos,
                &mut yaw,
                &mut speed,
                None,
                &mut 0.0,
            );
            assert!(matches!(result, Sweep::Clear(_)), "{result:?}");
            assert_eq!(pos, Vec3::X * 0.25);
            assert_eq!(speed, 15.0);
        }
    }

    #[test]
    fn initial_overlap_blocks_only_deeper_motion() {
        for (wall_x, expected) in [(-81.0, 10.0), (81.0, 0.0)] {
            let mut phys = PhysState::default();
            assert!(phys
                .world
                .add_static_box(501, [wall_x, 0.0, 50.0], [2.0, 100.0, 50.0]));
            let (mut pos, mut yaw, mut speed) = (Vec3::X * 10.0, 0.0, MAX_SPEED);
            constrain(
                &mut phys,
                (Vec3::ZERO, 0.0),
                &mut pos,
                &mut yaw,
                &mut speed,
                None,
                &mut 0.0,
            );
            assert_eq!(pos.x, expected);
        }
    }

    #[test]
    fn plant_on_character_ignored_layer_does_not_block() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        let mut phys = PhysState::default();
        let plant = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: fnv_phys::layers::TRANSPARENT_SMALL,
            mass: 10.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box {
                half_extents: [2.0, 20.0, 40.0],
            }
            .into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let report = phys.world.add_ref(
            &fnv_phys::RefPose {
                form_id: 1077388,
                position: [102.0, 0.0, 50.0],
                rotation: Iso::IDENTITY.rotation,
                scale: 1.0,
            },
            &[plant],
        );
        assert_eq!(report.colliders, 1);
        let (mut pos, mut yaw, mut speed) = (Vec3::X * 35.0, 0.0, MAX_SPEED);
        let result = constrain(
            &mut phys,
            (Vec3::ZERO, yaw),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert!(matches!(result, Sweep::Clear(_)));
        assert_eq!((pos.x, speed), (35.0, MAX_SPEED));
    }

    #[test]
    fn glancing_hit_keeps_most_speed() {
        let v = rebound(
            Vec3::new(350.0, 350.0 * 3.0_f32.sqrt(), 0.0),
            [-1.0, 0.0, 0.0],
        );
        assert!(v.x < 0.0 && v.y > 560.0 && v.length() < MAX_SPEED);
    }

    /// A bike at `speed` u/s running at `fps` into loose boxes of `masses`, one behind the other,
    /// with a wall behind them when `wall`: the speed it ends at, the speed the first box got,
    /// and whether something was felt and whether it hit as a wall.
    fn into_loose(masses: &[f32], wall: bool, speed: f32, fps: f32) -> (f32, f32, bool, bool) {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        let mut phys = PhysState::default();
        for (i, &mass) in masses.iter().enumerate() {
            let thing = CollisionObject {
                node: None,
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: fnv_phys::layers::CLUTTER,
                mass,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Box { half_extents: [8.0, 8.0, 8.0] }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            };
            let pose = fnv_phys::RefPose {
                form_id: 902 + i as u32,
                position: [200.0 + 30.0 * i as f32, 0.0, 50.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            };
            assert_eq!(phys.world.add_ref(&pose, &[thing]).colliders, 1);
        }
        if wall {
            assert!(phys.world.add_static_box(500, [600.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        }
        let (mut pos, mut yaw, mut now) = (Vec3::ZERO, 0.0_f32, speed);
        let (mut felt, mut walled) = (false, false);
        for _ in 0..(3.0 * fps) as u32 {
            if pos.x > 600.0 || walled {
                break;
            }
            let from = (pos, yaw);
            pos.x += now / fps;
            match constrain(&mut phys, from, &mut pos, &mut yaw, &mut now, None, &mut 0.0) {
                Sweep::Loose(..) => felt = true,
                Sweep::Hit(..) => walled = true,
                _ => {}
            }
        }
        let theirs = phys.world.ref_velocity(902).map_or(0.0, |v| v[0]);
        (now, theirs, felt, walled)
    }

    #[test]
    fn a_loose_thing_costs_the_bike_its_momentum_and_no_more() {
        let kept = |speed: f32, masses: &[f32]| masses.iter().fold(speed, |v, m| v * (1.0 - m / (LADEN_BIKE_MASS + m)));
        // 30 and 100 km/h, at 144, 60 and 30 steps a second.
        for speed in [583.0_f32, 1944.0] {
            for fps in [144.0_f32, 60.0, 30.0] {
                for mass in [1.0_f32, 2.5, 10.0, 60.0, 300.0] {
                    let (ends, theirs, felt, walled) = into_loose(&[mass], false, speed, fps);
                    let what = format!("{mass} at {speed} u/s, {fps} fps: bike {ends}, thing {theirs}");
                    assert!(!walled, "{what}");
                    assert!((ends - kept(speed, &[mass])).abs() < 1.0, "{what}");
                    assert!(theirs > ends, "it gets out of the way: {what}");
                    assert_eq!(felt, mass >= LOOSE_FELT, "{what}");
                }
                // A tumbleweed costs less than 1 km/h (19 u/s).
                assert!(speed - into_loose(&[2.5], false, speed, fps).0 < 19.0);
                // Eight tumbleweeds, or eight cans, are no wall.
                for mass in [2.5_f32, 10.0] {
                    let (ends, _, _, walled) = into_loose(&[mass; 8], false, speed, fps);
                    assert!(!walled && (ends - kept(speed, &[mass; 8])).abs() < 2.0, "eight of {mass}: {ends}");
                }
                // No mass: light.
                let (ends, _, felt, walled) = into_loose(&[0.0], false, speed, fps);
                assert!(!walled && !felt && ends > 0.99 * speed, "no mass: {ends}");
                // A wall behind a tumbleweed is still a wall.
                let (ends, _, _, walled) = into_loose(&[2.5], true, speed, fps);
                assert!(walled && ends < 0.5 * speed, "wall: {ends}");
            }
        }
        // Only the heavy one takes enough speed to throw, and only when fast.
        let threw = |mass: f32, speed: f32| mass >= LOOSE_THROWS && loose_hit(speed, mass).0 >= CRASH_IMPACT_SPEED;
        assert!(!threw(2.5, 1944.0) && !threw(60.0, 1944.0) && !threw(300.0, 583.0) && threw(300.0, 1944.0));
    }

    #[test]
    fn diagonal_hit_slides_along_wall() {
        let mut phys = PhysState::default();
        assert!(phys
            .world
            .add_static_box(500, [85.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        let mut yaw = std::f32::consts::FRAC_PI_4;
        let mut pos = Vec3::new(20.0, 20.0, 0.0);
        let mut speed = MAX_SPEED;
        let result = constrain(
            &mut phys,
            (Vec3::ZERO, yaw),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert!(matches!(result, Sweep::Hit(..)));
        assert!(pos.x < 7.0 && (19.0..20.0).contains(&pos.y));
        assert!((speed - 481.0).abs() < 1.0);
    }

    #[test]
    fn reverse_backs_out_of_contact_and_caps() {
        let mut phys = PhysState::default();
        assert!(phys
            .world
            .add_static_box(500, [HALF[0] + 2.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
        let brake = RideControls {
            brake: 1.0,
            ..default()
        };
        let mut assist = DriveAssist::default();
        // Holding brake <= 0.6 s while stopped keeps the bike stationary.
        for _ in 0..10 {
            let (rev, _) = assist.step(speed, brake, MAX_DT);
            assert!(!rev);
            speed = next_speed(speed, brake.gas, brake.brake, rev, MAX_SPEED, MAX_DT);
            assert_eq!(speed, 0.0);
        }
        // Holding brake past 0.6 s engages slow reverse.
        let mut reversing = false;
        for _ in 0..4 {
            let (rev, _) = assist.step(speed, brake, MAX_DT);
            reversing = rev;
            if reversing {
                break;
            }
        }
        assert!(reversing);
        Bank::default().integrate_scaled(
            686.0,
            &mut pos,
            &mut yaw,
            &mut speed,
            RideStep::new(brake, true, false, MAX_SPEED, MAX_DT),
        );
        let result = constrain(
            &mut phys,
            (Vec3::ZERO, 0.0),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert!(matches!(result, Sweep::Clear(_)));
        assert!(pos.x < 0.0 && speed < 0.0 && speed > -REVERSE_SPEED);
        for _ in 0..20 {
            speed = next_speed(speed, 0.0, 1.0, true, MAX_SPEED, MAX_DT);
            assert!(speed >= -REVERSE_SPEED);
        }
        assert_eq!(speed, -REVERSE_SPEED);
    }

    #[test]
    fn steer_from_rest_with_throttle_or_brake() {
        for (controls, reversing) in [
            (
                RideControls {
                    gas: 1.0,
                    steer: 1.0,
                    ..default()
                },
                false,
            ),
            (
                RideControls {
                    brake: 1.0,
                    steer: 1.0,
                    ..default()
                },
                true,
            ),
        ] {
            let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
            Bank::default().integrate_scaled(
                686.0,
                &mut pos,
                &mut yaw,
                &mut speed,
                RideStep::new(controls, reversing, false, MAX_SPEED, MAX_DT),
            );
            assert_eq!(yaw, TURN_CREEP * MAX_DT);
        }
    }

    #[test]
    fn sweep_stops_one_unit_before_wall_and_excludes_rider() {
        let mut phys = PhysState::default();
        phys.player = Some(phys.world.add_character(
            0,
            fnv_phys::CharacterParams::default(),
            [0.0; 3],
        ));
        assert!(phys
            .world
            .add_static_box(500, [102.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        // An overlapping rear wall must not mask the forward wall.
        assert!(phys
            .world
            .add_static_box(501, [-81.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
        let (mut pos, mut yaw, mut speed) = (Vec3::X * 35.0, 0.0, MAX_SPEED);
        constrain(
            &mut phys,
            (Vec3::ZERO, 0.0),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert!((pos.x - 18.5).abs() < 0.1, "{pos:?}");
        assert!(speed.is_finite() && (speed + 105.0).abs() < 0.1);
        assert!(pos.is_finite() && yaw.is_finite());
    }

    /// A mod's rig that is solid for the world (a standing horse) is a wall for a bike, driven here or
    /// for a friend, unless it ignores who is on the bike.
    #[test]
    fn a_ride_stops_at_a_solid_rig_and_passes_one_that_ignores_its_riders() {
        use fnv_phys::rig_collision::{Geometry, Primitive};
        use std::sync::Arc;
        let friend = 0xFF00_0801;
        let ride = |rig: &Primitive, driver: u32, pillion: Option<u32>, from: Vec3, turn: f32, way: f32| {
            let mut phys = PhysState::default();
            phys.world.sync_rig_colliders([rig.clone()]);
            let (mut pos, mut yaw, mut speed) = (from + Vec3::X * way * 35.0, turn, MAX_SPEED * way);
            let sweep = constrain_with_pillion(&mut phys, (from, 0.0), &mut pos, &mut yaw, &mut speed,
                ([None, pillion], driver, STEP_HEIGHT, 0.0), &mut 0.0);
            (sweep, pos.x, yaw)
        };
        let player = FormId::PLAYER_REF.0;
        let horse = Primitive {
            rig: 1,
            geometry: Geometry::Capsule(20.0, 24.0),
            pos: [120.0, 0.0, 76.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            actors: true,
            world: true,
            ignore: Arc::from([0u32; 0]),
        };
        // Straight at it: a unit short of it, the box being 80.5 long.
        let (sweep, x, _) = ride(&horse, player, None, Vec3::ZERO, 0.0, 1.0);
        assert!(matches!(sweep, Sweep::Hit(_, _, hit) if hit.owner.is_none() && hit.throws()), "{sweep:?}");
        assert!((x - 18.5).abs() < 0.2, "{x}");
        let (sweep, ..) = ride(&horse, friend, None, Vec3::ZERO, 0.0, 1.0);
        assert!(matches!(sweep, Sweep::Hit(..)), "{sweep:?}");
        // In it already, it backs out.
        let (sweep, ..) = ride(&horse, player, None, Vec3::X * 25.0, 0.0, -1.0);
        assert!(matches!(sweep, Sweep::Clear(_)), "{sweep:?}");
        // Beside it, the front does not swing in.
        let beside = Primitive { pos: [70.0, 50.0, 76.0], ..horse.clone() };
        assert_eq!(ride(&beside, player, None, Vec3::ZERO, 0.2, 0.0).2, 0.0);
        // Not for a rig that only people bump into, nor one that ignores the driver or the pillion.
        let people = Primitive { world: false, ..horse.clone() };
        let (own, theirs) = (Primitive { ignore: Arc::from([0]), ..horse.clone() }, Primitive { ignore: Arc::from([friend]), ..horse });
        for (rig, driver, pillion) in [(&people, player, None), (&own, player, None), (&theirs, friend, None),
            (&theirs, player, Some(friend)), (&own, friend, Some(player))] {
            let (sweep, ..) = ride(rig, driver, pillion, Vec3::ZERO, 0.0, 1.0);
            assert!(matches!(sweep, Sweep::Clear(_)), "{driver} {pillion:?}: {sweep:?}");
        }
        let (sweep, ..) = ride(&theirs, player, None, Vec3::ZERO, 0.0, 1.0);
        assert!(matches!(sweep, Sweep::Hit(..)), "{sweep:?}");
    }

    /// A horse walked over a standing bike and touches both its ends: either gear leads out, a little
    /// turned too, but not through a wall, and back in it is a wall again.
    #[test]
    fn a_ride_gets_out_of_a_rig_that_walked_over_it() {
        use fnv_phys::rig_collision::{Geometry, Primitive};
        let part = |x: f32| Primitive {
            rig: 1,
            geometry: Geometry::Box([4.0, 100.0, 60.0]),
            pos: [x, 0.0, 51.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            actors: true,
            world: true,
            ignore: std::sync::Arc::from([0u32; 0]),
        };
        for (way, turn, wall) in [(1.0, 0.0, false), (-1.0, 0.0, false), (1.0, 0.02, false), (1.0, 0.0, true)] {
            let mut phys = PhysState::default();
            phys.world.sync_rig_colliders([part(78.0), part(-78.0)]);
            if wall {
                assert!(phys.world.add_static_box(500, [122.0, 0.0, 50.0], [2.0, 100.0, 50.0]));
            }
            let mut ride = |at: &mut Vec3, yaw: &mut f32, way: f32, turn: f32| {
                let (from, mut speed) = ((*at, *yaw), 120.0 * way);
                *yaw += turn;
                *at += Quat::from_rotation_z(*yaw) * Vec3::X * (2.0 * way);
                constrain(&mut phys, from, at, yaw, &mut speed, None, &mut 0.0)
            };
            let (mut at, mut yaw) = (Vec3::ZERO, 0.0);
            let first = ride(&mut at, &mut yaw, way, turn);
            assert!(matches!(first, Sweep::Clear(_)) && yaw == turn, "{way} {turn}: {first:?} {yaw}");
            for _ in 0..100 {
                ride(&mut at, &mut yaw, way, 0.0);
            }
            if wall {
                assert!((at.x - 38.5).abs() < 0.2, "{at:?}");
                continue;
            }
            assert!((at.x * way - 202.0).abs() < 1.0, "{way} {turn}: {at:?}");
            for _ in 0..100 {
                ride(&mut at, &mut yaw, -way, 0.0);
            }
            assert!(at.x * way > 160.0, "{way} {turn}: back in it, {at:?}");
        }
    }

    #[test]
    fn getting_off_passes_over_a_side_with_a_solid_rig() {
        use fnv_phys::rig_collision::{Geometry, Primitive};
        let side = |parts: &[Primitive]| {
            let mut phys = PhysState::default();
            assert!(phys.world.add_static_box(500, [0.0, 0.0, -10.0], [500.0, 500.0, 10.0]));
            phys.player = Some(phys.world.add_character(0, fnv_phys::CharacterParams::default(), [0.0; 3]));
            phys.world.sync_rig_colliders(parts.iter().cloned());
            find_safe_dismount_spot(&mut phys, [0.0; 3], [0.0, 0.0, 0.0, 1.0], [100.0, 0.0, 24.0])
        };
        let horse = Primitive {
            rig: 1,
            geometry: Geometry::Capsule(24.0, 30.0),
            pos: [100.0, 0.0, 60.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            actors: true,
            world: true,
            ignore: std::sync::Arc::from([0u32; 0]),
        };
        assert_eq!(side(&[])[0], 100.0);
        assert_eq!(side(std::slice::from_ref(&horse))[0], -100.0);
        let other = Primitive { rig: 2, pos: [-100.0, 0.0, 60.0], ..horse.clone() };
        assert_eq!(side(&[horse.clone(), other])[..2], [0.0, -140.0], "behind it");
        assert_eq!(side(&[Primitive { ignore: std::sync::Arc::from([0]), ..horse.clone() }])[0], 100.0);
        assert_eq!(side(&[Primitive { actors: false, ..horse.clone() }])[0], 100.0);
        // Everywhere: the first spot, as without it.
        assert_eq!(side(&[Primitive { geometry: Geometry::Box([400.0; 3]), ..horse }])[0], 100.0);
    }

    #[test]
    fn a_bike_on_its_side_stops_at_a_solid_rig() {
        use fnv_phys::rig_collision::{Geometry, Primitive};
        let mut phys = PhysState::default();
        for (world, x) in [(false, 30.0), (true, 10.0)] {
            phys.world.sync_rig_colliders([Primitive {
                rig: 1,
                geometry: Geometry::Box([7.0, 100.0, 60.0]),
                pos: [95.0, 0.0, 30.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                actors: true,
                world,
                ignore: std::sync::Arc::from([0u32; 0]),
            }]);
            let (mut pos, mut speed, mut slip) = (Vec3::ZERO, 600.0, 0.0);
            constrain_downed_slide(
                &mut phys,
                DownedPose { pos: Vec3::ZERO, yaw: 0.0, pitch: 0.0, lean: 0.0 },
                &mut pos,
                &mut speed,
                &mut slip,
                None,
                0.05,
            );
            assert!((pos.x - x).abs() < 0.2, "{world}: {pos:?}");
        }
    }

    #[test]
    fn turn_into_wall_is_rejected_even_at_rest() {
        let mut phys = PhysState::default();
        assert!(phys
            .world
            .add_static_box(501, [0.0, 33.0, 50.0], [100.0, 2.0, 50.0]));
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, TURN_HIGH * MAX_DT, 0.0);
        constrain(
            &mut phys,
            (Vec3::ZERO, 0.0),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert_eq!(yaw, 0.0);
        yaw = 0.01;
        constrain(
            &mut phys,
            (Vec3::ZERO, 0.0),
            &mut pos,
            &mut yaw,
            &mut speed,
            None,
            &mut 0.0,
        );
        assert_eq!(yaw, 0.01);
    }

    #[test]
    fn full_turn_banks_about_the_contact_line() {
        for sign in [-1.0, 1.0] {
            let rate = sign * turn_rate(650.0, MAX_SPEED);
            let mut bank = Bank::default();
            let first = bank.steer(rate, 650.0, 686.0, 1.0 / 60.0);
            assert!(first.abs() < rate.abs() * 0.1);
            for _ in 0..120 {
                bank.steer(rate, 650.0, 686.0, 1.0 / 60.0);
            }
            let lean = bank.angle;
            assert!((686.0 * lean.tan() / 650.0 - rate).abs() < 1e-5);
            let rotation = bike_rotation(FRAC_PI_2, 0.0, lean);
            assert!((rotation * Vec3::X).distance(Vec3::NEG_Z) < 1e-5);
            assert!(((rotation * Vec3::Y).x + lean.sin()).abs() < 1e-5);
        }
    }

    #[test]
    fn roll_tracks_distance_and_lean_relaxes() {
        let revolution = 23.2 * std::f32::consts::TAU;
        let angle = wheel_angle(wheel_angle(0.0, revolution * 0.75), revolution * 0.5);
        assert!((angle + FRAC_PI_2).abs() < 1e-5);
        assert_eq!(wheel_angle(0.0, 23.2), -1.0);
        assert_eq!(wheel_angle(-1.0, 0.0), -1.0);
        let mut bank = Bank::default();
        for _ in 0..60 {
            bank.steer(3.0, MAX_SPEED, 686.0, MAX_DT);
        }
        assert!((bank.angle - BANK_LIMIT).abs() < 1e-5);
        assert_eq!(bank.steer(-TURN_CREEP, -20.0, 686.0, MAX_DT), -TURN_CREEP);
        assert!(bank.angle < BANK_LIMIT);
    }
    #[test]
    fn stop_releases_over_three_tenths() {
        let mut stop = Stop::default();
        stop.step(Some(Vec3::ZERO), FOOT_TIME);
        assert_eq!(stop.blend(), 1.0);
        stop.step(None, FOOT_TIME * 0.5);
        assert_eq!(stop.blend(), 0.5);
        stop.step(None, FOOT_TIME * 0.5);
        assert!(stop.ground.is_none());
    }

    #[test]
    fn bars_ease_clamp_and_return_to_rest() {
        let step = steer_angle(0.0, 1.0, 0.0, 0.01);
        assert!((step - 0.06).abs() < 1e-6);
        assert_eq!(steer_angle(0.0, 2.0, 0.0, 1.0), MAX_STEER_ANGLE);
        assert_eq!(steer_angle(0.0, -2.0, 0.0, 1.0), -MAX_STEER_ANGLE);
        assert_eq!(steer_angle(step, 0.0, 0.0, 0.05), 0.0);
        assert!((steer_angle(0.0, 1.0, MAX_SPEED, 1.0) - FAST_LOCK).abs() < 1e-6);
    }

    #[test]
    fn drawn_bars_start_softly_and_do_not_swing_past() {
        let (mut shown, mut rate) = (0.0, 0.0);
        let mut run = |seconds: f32, target: f32| {
            for _ in 0..(seconds * 60.0).round() as usize {
                ease_bars(&mut shown, &mut rate, target, 1.0 / 60.0);
                assert!((0.0..=MAX_STEER_ANGLE).contains(&shown), "{shown}");
            }
            shown
        };
        assert!(run(1.0 / 60.0, MAX_STEER_ANGLE) < 0.05 * MAX_STEER_ANGLE);
        assert!(run(0.3, MAX_STEER_ANGLE) > 0.9 * MAX_STEER_ANGLE);
        assert!((run(1.0, MAX_STEER_ANGLE) - MAX_STEER_ANGLE).abs() < 1e-4);
        assert!(run(1.0, 0.0) < 1e-4);
    }

    #[test]
    fn idle_roll_is_bounded_and_fades_out() {
        let peak = 0.25 / IDLE_HZ;
        assert!((vibration(peak, 0.0) - IDLE_ROLL).abs() < 1e-7);
        assert_eq!(vibration(peak, -STOP_SPEED), 0.0);
        assert_eq!(vibration(peak, MAX_SPEED), 0.0);
    }

    #[test]
    fn view_tracks_heading_clamps_and_recenters_after_delay() {
        let mut look = Look::default();
        assert_eq!(look.update(0.7, Vec2::ZERO, 0.1), (0.7, REST_PITCH));
        let (yaw, pitch) = look.update(0.0, Vec2::splat(5.0), 0.1);
        assert_eq!(yaw, 100f32.to_radians());
        assert!((pitch - 45f32.to_radians()).abs() < 1e-6);
        assert_eq!(look.update(1.0, Vec2::ZERO, 1.5), (yaw + 1.0, pitch));
        assert!(look.update(1.0, Vec2::ZERO, 0.2).0 < yaw + 1.0);
        let (yaw, pitch) = look.update(0.0, Vec2::splat(-5.0), 0.1);
        assert_eq!(yaw, -100f32.to_radians());
        assert!((pitch + 60f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn acceleration_tapers_and_caps() {
        let step = |v| next_speed(v, 1.0, 0.0, false, MAX_SPEED, 0.01) - v;
        assert!(step(0.0) > step(500.0) && step(500.0) > 0.0);
        assert_eq!(step(MAX_SPEED), 0.0);
        assert_eq!(next_speed(100.0, 1.0, 0.0, false, 50.0, MAX_DT), 50.0);
    }
    #[test]
    fn brake_beats_drag() {
        let coast = next_speed(500.0, 0.0, 0.0, false, MAX_SPEED, MAX_DT);
        assert!(coast < 500.0 && next_speed(500.0, 0.0, 1.0, false, MAX_SPEED, MAX_DT) < coast);
    }
    #[test]
    fn steering_tapers_and_stops() {
        assert_eq!(turn_rate(0.0, MAX_SPEED), 0.0);
        assert!(turn_rate(1.0, MAX_SPEED) > turn_rate(350.0, MAX_SPEED));
        assert!((turn_rate(MAX_SPEED, MAX_SPEED) - TURN_HIGH).abs() < 1e-6);
    }
    #[test]
    fn idle_stays_put_and_braking_reaches_zero_before_reverse() {
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
        Bank::default().integrate_scaled(
            686.0,
            &mut pos,
            &mut yaw,
            &mut speed,
            RideStep::new(RideControls::default(), false, false, MAX_SPEED, MAX_DT),
        );
        assert_eq!(pos, Vec3::ZERO);
        speed = MAX_SPEED;
        for _ in 0..20 {
            Bank::default().integrate_scaled(
                686.0,
                &mut pos,
                &mut yaw,
                &mut speed,
                RideStep::new(
                    RideControls {
                        brake: 1.0,
                        ..default()
                    },
                    false,
                    false,
                    MAX_SPEED,
                    MAX_DT,
                ),
            );
            assert!(speed >= 0.0);
            if speed == 0.0 {
                break;
            }
        }
        assert_eq!(speed, 0.0);
    }

    #[test]
    fn full_throttle_accelerates_then_covers_one_seconds_cruise_distance() {
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
        let controls = RideControls {
            gas: 1.0,
            ..default()
        };
        for _ in 0..60 {
            Bank::default().integrate_scaled(
                686.0,
                &mut pos,
                &mut yaw,
                &mut speed,
                RideStep::new(controls, false, false, MAX_SPEED, 1.0 / 60.0),
            );
        }
        assert!(speed > 0.95 * MAX_SPEED && speed <= MAX_SPEED);
        speed = MAX_SPEED;
        assert!(pos.x > 0.0 && pos.x < MAX_SPEED);
        let start = pos;
        for _ in 0..60 {
            Bank::default().integrate_scaled(
                686.0,
                &mut pos,
                &mut yaw,
                &mut speed,
                RideStep::new(controls, false, false, MAX_SPEED, 1.0 / 60.0),
            );
        }
        assert!((pos - start - Vec3::X * MAX_SPEED).length() < 0.01);
    }

    #[test]
    fn steering_turns_about_z_and_large_steps_are_clamped() {
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, MAX_SPEED);
        let controls = RideControls {
            gas: 1.0,
            steer: 1.0,
            ..default()
        };
        let mut bank = Bank::default();
        bank.integrate_scaled(
            686.0,
            &mut pos,
            &mut yaw,
            &mut speed,
            RideStep::new(controls, false, false, MAX_SPEED, 10.0),
        );
        assert!(yaw < TURN_HIGH * MAX_DT);
        assert!((pos.length() - MAX_SPEED * MAX_DT).abs() < 1e-4);
        assert!(pos.y > 0.0);
        for _ in 1..20 {
            bank.integrate_scaled(
                686.0,
                &mut pos,
                &mut yaw,
                &mut speed,
                RideStep::new(controls, false, false, MAX_SPEED, MAX_DT),
            );
        }
        assert!((0.8 * TURN_HIGH..TURN_HIGH).contains(&yaw));
    }

    #[test]
    fn console_checks_speed_and_mounts_nearest() {
        let mut world = World::new();
        world.init_resource::<RideToggle>();
        world.init_resource::<PlayerControl>();
        world.init_resource::<PlayerSeat>();
        world.init_resource::<PhysState>();
        world.insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 50.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        });
        let mut spawn = |x| {
            let root = world
                .spawn((Transform::from_xyz(x, 0.0, 0.0), Visibility::Inherited))
                .id();
            let rider = world.spawn((Transform::IDENTITY, ChildOf(root))).id();
            world.entity_mut(root).insert(RideMesh {
                rider,
                seat_rear: None,
                steer: None,
                grip_l: None,
                grip_r: None,
                peg_l: None,
                peg_r: None,
                wheel_f: None,
                wheel_r: None,
                display_name: None,
                stand: None,
            });
            root
        };
        spawn(300.0);
        let near = spawn(100.0);
        assert_eq!(console_reply(&mut world, "mount".into()), "bike: mounted");
        assert_eq!(
            world
                .resource::<RideToggle>()
                .mounted
                .as_ref()
                .unwrap()
                .root,
            near
        );
        assert!(console_reply(&mut world, "status".into()).contains("collider=0x"));
        console_reply(&mut world, "cam 90 4".into());
        let (yaw, distance) = world.resource::<RideToggle>().orbit.unwrap();
        assert!((yaw - FRAC_PI_2).abs() < 1e-6);
        assert_eq!(distance, 280.0);
        console_reply(&mut world, "cam 0".into());
        assert!(world.resource::<RideToggle>().orbit.is_none());
        assert!(console_reply(&mut world, "speed 450".into()).contains("450"));
        for bad in ["speed NaN", "speed 0", "speed -1"] {
            assert!(console_reply(&mut world, bad.into()).contains("expected"));
        }
        assert!(console_reply(&mut world, "speed".into()).contains("450"));
        assert_eq!(
            console_reply(&mut world, "dismount".into()),
            "bike: dismounted"
        );
        world.despawn(near);
        world.run_system_cached(sync_chassis).unwrap();
        assert_eq!(world.resource::<RideToggle>().chassis.len(), 1);
        assert_eq!(world.resource::<PhysState>().world.npc_obstacles().count(), 1);
    }

    #[test]
    fn activate_respects_disabled_state_then_mounts_dismounts_and_remounts() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .add_plugins(CodemodRidePlugin)
            .init_resource::<Time<Fixed>>()
            .init_resource::<PlayerSeat>()
            .init_resource::<PlayerControl>()
            .init_resource::<PhysState>()
            .init_resource::<Target>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 50.0,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            });
        let world = app.world_mut();
        world.resource_mut::<PlayerControl>().weapon_out = true;
        let at = space::to_bevy([0.0, 80.0, 0.0]);
        let root = world
            .spawn((Transform::from_translation(at), Visibility::Inherited))
            .id();
        let rider = world
            .spawn((Transform::from_xyz(0.0, 40.0, 0.0), ChildOf(root)))
            .id();
        let rest = Quat::from_rotation_z(0.45);
        let steer = world
            .spawn((Transform::from_rotation(rest), ChildOf(root)))
            .id();
        let grip = world
            .spawn((Transform::from_xyz(0.0, 0.0, -25.0), ChildOf(steer)))
            .id();
        let peg = world
            .spawn((Transform::from_xyz(6.0, 2.0, -15.0), ChildOf(root)))
            .id();
        world.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: Some(steer),
            grip_l: Some(grip),
            grip_r: None,
            peg_l: Some(peg),
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });
        world.spawn((
            ChildOf(root),
            Aabb {
                center: Vec3::ZERO.into(),
                half_extents: Vec3::splat(10.0).into(),
            },
            GlobalTransform::from_translation(at + Vec3::Y * 50.0),
            InheritedVisibility::VISIBLE,
            Visibility::Inherited,
        ));
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyE);
        app.update();
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert_eq!(*app.world().resource::<PlayerSeat>(), PlayerSeat::default());
        // This minimal app has no input plugin to clear the press between frames.
        app.world_mut().resource_mut::<RideToggle>().enabled = true;
        app.update();
        let seat = app.world().resource::<PlayerSeat>();
        assert_eq!(seat.hold, Some([0.0, 80.0, 40.0]));
        assert!(seat.game && seat.seated);
        assert!(!app.world().resource::<PlayerControl>().weapon_out);
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
        assert_eq!(
            app.world().resource::<Player>().body_eye,
            Some([0.0, 80.0, 89.0])
        );

        app.world_mut().run_system_cached(sync_chassis).unwrap();
        let id = app.world().resource::<RideToggle>().chassis[&root];
        app.world_mut()
            .resource_mut::<ControlConsumeState>()
            .clear_frame();
        app.update(); // The same synthetic Activate edge dismounts.
        assert!(app.world().resource::<PlayerSeat>().hold.is_none());
        assert!(app.world().resource::<PlayerControl>().weapon_out);
        assert!(
            Vec3::from_array(app.world().resource::<Player>().feet)
                .distance(Vec3::new(0.0, 180.0, 24.0))
                < 0.01
        );
        assert!(app
            .world()
            .resource::<PhysState>()
            .world
            .ref_object_keyframed(id, 0));
        // Face the bike again from the left exit.
        let mut player = app.world_mut().resource_mut::<Player>();
        player.heading = std::f32::consts::PI;
        player.pitch = (-24f32).atan2(100.0);
        app.world_mut()
            .resource_mut::<ControlConsumeState>()
            .clear_frame();
        app.update();
        assert!(app.world().resource::<PlayerSeat>().hold.is_some());
        let pose = app.world().resource::<RideToggle>().pose().unwrap();
        assert!(pose.grips[0].unwrap().distance(Vec3::new(0.0, 105.0, 0.0)) < 1e-4);
        assert!(pose.grips[1].is_none());
        assert_eq!(pose.pegs, [Some(Vec3::new(6.0, 95.0, 2.0)), None]);
        app.world_mut()
            .get_mut::<Transform>(steer)
            .unwrap()
            .rotation = rest * Quat::from_rotation_y(0.3);
        app.world_mut().run_system_cached(sync_seat).unwrap();
        let turned = app.world().resource::<RideToggle>().pose().unwrap();
        assert!(turned.grips[0].unwrap().distance(pose.grips[0].unwrap()) > 7.0);
        app.world_mut()
            .run_system_cached(|mut ride: ResMut<RideToggle>, mut commands: Commands| {
                assert!(!ride.toggle(&mut commands));
            })
            .unwrap();
        assert!(app.world().resource::<RideToggle>().mounted.is_none());
        assert_eq!(*app.world().resource::<PlayerSeat>(), PlayerSeat::default());
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
        // Turned back by the same angle: equal but for rounding.
        assert!(app.world().get::<Transform>(steer).unwrap().rotation.dot(rest).abs() > 1.0 - 1e-5);
        assert!(app.world().resource::<Player>().body_eye.is_none());
        assert!(app.world().resource::<PlayerControl>().weapon_out);
        assert!(!app
            .world()
            .resource::<PhysState>()
            .world
            .ref_object_keyframed(id, 0));
    }

    #[test]
    fn crash_triggers_only_above_normal_loss_or_fall_speed_thresholds() {
        assert_eq!(normal_loss(Vec3::new(450.0, 0.0, 0.0), [-1.0, 0.0, 0.0]), 450.0);
        assert_eq!(crash_trigger(699.9, 0.0), None);
        assert_eq!(crash_trigger(700.0, 0.0), Some(700.0));
        // 30 deg glance at 1100 u/s loses 550 u/s along normal: keeps bounce.
        let glance_30 = normal_loss(
            Vec3::new(1100.0 * 30f32.to_radians().cos(), 1100.0 * 30f32.to_radians().sin(), 0.0),
            [0.0, -1.0, 0.0],
        );
        assert!((glance_30 - 550.0).abs() < 0.1);
        assert_eq!(crash_trigger(glance_30, 0.0), None);
        // 45 deg hit at 1100 u/s loses ~778 u/s along normal: crashes.
        let hit_45 = normal_loss(
            Vec3::new(1100.0 * 45f32.to_radians().cos(), 1100.0 * 45f32.to_radians().sin(), 0.0),
            [0.0, -1.0, 0.0],
        );
        assert!(hit_45 > CRASH_IMPACT_SPEED);
        assert_eq!(crash_trigger(hit_45, 0.0), Some(hit_45));
        // Hard fall landing: <= 900 keeps bounce, > 900 crashes.
        assert_eq!(crash_trigger(0.0, CRASH_FALL_SPEED), None);
        assert_eq!(crash_trigger(0.0, 901.0), Some(901.0));
    }

    #[test]
    fn crash_throw_conserves_momentum_adds_pitch_over_and_allows_high_speed() {
        let bike_pos = Vec3::new(10.0, 20.0, 0.0);
        let pivot = bike_pos + Vec3::new(-10.0, 0.0, 45.0);
        let straight = crash_throw(
            bike_pos,
            pivot,
            Vec3::new(700.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::X,
            700.0,
        );
        assert!((straight.throw_vel.x - 700.0).abs() < 1e-3);
        assert!(straight.throw_vel.y.abs() < 1e-3);
        assert!((CRASH_PITCH_UP_MIN..=CRASH_PITCH_UP_MAX).contains(&straight.throw_vel.z));
        // Head above pelvis pitches forward over the bars; feet below pelvis trail behind.
        let head_delta = straight.angvel.cross(Vec3::Z * 35.0);
        let feet_delta = straight.angvel.cross(Vec3::Z * -25.0);
        assert!(head_delta.x > 50.0 && feet_delta.x < -30.0);
        // No speed clamp under CRASH_MAX_SPEED (2000 u/s since 12-17).
        let fast = crash_throw(
            bike_pos,
            pivot,
            Vec3::new(1800.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::X,
            1800.0,
        );
        assert!((fast.throw_vel.x - 1800.0).abs() < 1e-3);
        assert!((fast.throw_vel.z - CRASH_PITCH_UP_MAX).abs() < 1e-3);
        // Bike lean and turn angular velocity carry into bone velocity: v_bike + w_bike x r.
        let bike_w = bike_angular_velocity(0.0, 0.8, 1.5, 0.0);
        let turning = crash_throw(
            bike_pos,
            pivot,
            Vec3::new(650.0, 0.0, 0.0),
            bike_w,
            Vec3::X,
            650.0,
        );
        let expected_y = bike_w.cross(pivot - bike_pos).y;
        assert!((turning.throw_vel.y - expected_y).abs() < 1e-3);
        assert!(expected_y > 50.0);
    }

    #[test]
    fn crash_fall_damage_follows_game_fall_rules() {
        let rules = crate::falls::FallRules::default();
        assert_eq!(rules.damage(equivalent_fall_height(700.0, 686.0)), 0.0);
        // Crash damage ramps 0 -> CRASH_DAMAGE_MAX and never kills outright (owner 12-17).
        assert_eq!(crash_fall_height(CRASH_IMPACT_SPEED), 0.0);
        let mid = rules.damage(crash_fall_height(1350.0));
        assert!((mid - 0.5 * CRASH_DAMAGE_MAX).abs() < 0.5, "{mid}");
        let wipeout = rules.damage(crash_fall_height(1913.9));
        assert!(wipeout > 40.0 && wipeout <= CRASH_DAMAGE_MAX + 0.5, "{wipeout}");
        let huge = rules.damage(crash_fall_height(5000.0));
        assert!((huge - CRASH_DAMAGE_MAX).abs() < 0.5, "{huge}");
    }

    /// Film w15-r5: a drop at 2655 took the engine's 60 health and a leg's 30 besides the mod's.
    #[test]
    fn a_hard_landing_is_the_mods_to_charge_for() {
        let rules = crate::falls::FallRules::default();
        let damage = |went| rules.damage(crash_fall_height(landing_hurts(went)));
        assert_eq!(damage(Vec3::new(-50.0, 0.0, -2655.0)), 0.0);
        // Thrown at full speed the rider still slides along the road.
        let slid = damage(Vec3::new(0.0, 1913.9, -2655.0));
        assert!(slid > 40.0 && slid <= CRASH_DAMAGE_MAX + 0.5, "{slid}");
    }

    #[test]
    fn downed_bike_tips_to_leaned_side_or_left_slides_and_spins_down() {
        assert_eq!(tip_side(0.0), 1.0);
        assert_eq!(tip_side(0.25), 1.0);
        assert_eq!(tip_side(-0.25), -1.0);
        let mut bike = DownedBike {
            pos: Vec3::ZERO,
            yaw: 0.0,
            speed: 300.0,
            slip: 0.0,
            start_lean: -0.2,
            target_lean: tip_side(-0.2) * TIP_ANGLE,
            tip_elapsed: 0.0,
            suspension: Suspension {
                comp: SAG,
                ..default()
            },
            spin: 0.0,
            wheel_speed: 600.0,
            wheels: [None, None],
            steering: None,
        };
        let mut lean = bike.lean();
        let mut spin_before = bike.spin;
        for _ in 0..8 {
            lean = bike.step_tip_and_spin(0.05);
        }
        // Tipped fully onto right side after 0.4 s.
        assert!((lean + TIP_ANGLE).abs() < 1e-4, "{lean}");
        assert!(bike.spin != spin_before);
        spin_before = bike.spin;
        // Continues sliding and spinning down until friction stops both.
        for _ in 0..40 {
            bike.step_tip_and_spin(0.05);
        }
        assert!(bike.settled());
        assert_eq!(bike.speed, 0.0);
        assert_eq!(bike.wheel_speed, 0.0);
        assert!(bike.spin != spin_before);
    }

    #[test]
    fn console_crash_dismounts_without_teleport_knocks_down_and_remounts_once_up() {
        let mut world = World::new();
        world.init_resource::<RideToggle>();
        world.insert_resource(PlayerControl {
            pov: Pov::Third,
            ..default()
        });
        world.init_resource::<PlayerSeat>();
        world.init_resource::<PhysState>();
        world.init_resource::<ControlLocks>();
        world.init_resource::<Messages<Fell>>();
        world.insert_resource(ScriptState::over_no_plugins());
        world.insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 50.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        });
        let root = world
            .spawn((Transform::from_xyz(100.0, 0.0, 0.0), Visibility::Inherited))
            .id();
        let rider = world
            .spawn((Transform::from_xyz(0.0, 45.0, 0.0), ChildOf(root)))
            .id();
        world.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: None,
            grip_l: None,
            grip_r: None,
            peg_l: None,
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });
        assert_eq!(console_reply(&mut world, "mount".into()), "bike: mounted");
        let seat_feet = world.resource::<Player>().feet;
        let chassis_id = world.resource::<RideToggle>().chassis[&root];
        {
            let mut ride = world.resource_mut::<RideToggle>();
            let m = ride.mounted.as_mut().unwrap();
            m.speed = 600.0;
            m.pose.lean = -0.25;
            ride.fov = Some((1.0, 1.0 + FOV_GAIN));
        }
        let reply = console_reply(&mut world, "crash".into());
        assert!(reply.contains("crashed"), "{reply}");
        assert!(world.resource::<RideToggle>().mounted.is_none());
        assert!(world.resource::<PlayerSeat>().hold.is_none());
        // No teleport to standing; third-person view handed over without snap.
        assert_eq!(world.resource::<Player>().feet, seat_feet);
        assert_eq!(world.resource::<PlayerControl>().pov, Pov::Third);
        assert_eq!(
            world
                .resource::<PhysState>()
                .world
                .ref_passes_ragdoll(chassis_id),
            None
        );
        // Game-side knockdown started with conserved speed + upward pitch-over.
        {
            let mut script = world.resource_mut::<ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.knockout(FormId::PLAYER_REF).is_some_and(|k| k.lying()));
            let shove = rt.game.take_shove(FormId::PLAYER_REF).expect("shove queued");
            assert!((shove[0] - 600.0).abs() < 0.5, "{shove:?}");
            assert!((CRASH_PITCH_UP_MIN..=CRASH_PITCH_UP_MAX).contains(&shove[2]));
        }
        let crash = world
            .resource_mut::<RideToggle>()
            .take_crash()
            .expect("rigid launch queued");
        assert_eq!(crash.root, root);
        assert_eq!(crash.chassis, Some(chassis_id));
        assert!(crash.push_dir[2] > 0.5);
        assert!(crash.angvel[1] > 0.0);
        assert!(crash.throw_dir[0] > 0.99 && crash.throw_dir[1].abs() < 0.05);
        // Downed bike tips onto the leaned right side. A 600 u/s crash is under the damage
        // ramp (CRASH_IMPACT_SPEED, owner 12-17), so no fall-damage message.
        assert!(world.resource::<RideToggle>().downed[&root].target_lean < 0.0);
        let falls: Vec<Fell> = world
            .resource::<Messages<Fell>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert!(falls.is_empty());
        // FOV restores cleanly once unmounted.
        let mut proj = Projection::Perspective(PerspectiveProjection {
            fov: 1.0 + FOV_GAIN,
            ..default()
        });
        world.resource_mut::<RideToggle>().restore_fov(Some(&mut proj));
        assert!(matches!(proj, Projection::Perspective(p) if p.fov == 1.0));
        // Cannot remount while knocked down, then remounts once back up.
        assert!(console_reply(&mut world, "mount".into()).contains("unavailable"));
        world
            .resource_mut::<ScriptState>()
            .rt
            .as_mut()
            .unwrap()
            .game
            .end_knockout(FormId::PLAYER_REF);
        // It lies on its right side, and its mod has it stood up over time.
        let token = HandleToken::new(7).unwrap();
        let bridge = crate::codemod_p2d::Phase2dBridge::new();
        let rise = RideRise { wait: 0.3, time: 0.8 };
        tell_ride(&bridge, fnv_codemod::phase2d::Phase2dCommand::SetRideRise { token, rise: Some(rise) });
        world.insert_resource(bridge);
        world.entity_mut(root).insert(crate::vehicle_custom::VehicleHandleToken(7));
        // Ridden once round before it fell.
        let lying = bike_rotation(std::f32::consts::TAU, 0.0, -TIP_ANGLE);
        world.get_mut::<Transform>(root).unwrap().rotation = lying;
        assert_eq!(console_reply(&mut world, "mount".into()), "bike: mounted");
        assert!(world.get::<Transform>(root).unwrap().rotation.angle_between(lying) < 1e-3);
        let mut ride = world.resource_mut::<RideToggle>();
        assert!(!ride.downed.contains_key(&root));
        let up = ride.rising_frame(root, bike_frame_from_rotation(lying)).expect("being stood up") * Vec3::Z;
        assert!(up.z > 0.99, "bodies go by the bike once up: {up}");
        let m = ride.mounted.as_mut().unwrap();
        assert_eq!(m.pose.lean, 0.0, "the ride goes by its own lean");
        let mut last = m.shown_lean();
        assert!((last + TIP_ANGLE).abs() < 1e-3, "{last}");
        for _ in 0..60 {
            m.stand.as_mut().unwrap().step((rise.wait + rise.time) / 60.0);
            let now = m.shown_lean();
            assert!(now >= last && now - last < 4_f32.to_radians(), "{now} after {last}");
            last = now;
        }
        assert!(last.abs() < 1e-3, "upright: {last}");
    }

    #[test]
    fn crash_camera_tracks_pelvis_from_behind_and_above_throw_within_range() {
        let mut phys = PhysState::default();
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        let mut cam = CrashCamera::new(&crash);
        let pelvis = [100.0, 0.0, 20.0];
        let mut view = Transform::from_translation(space::to_bevy([0.0, 0.0, 100.0]));
        let start = view.translation;
        // First step eases partway rather than snapping outright.
        cam.update(&mut phys, pelvis, &[], 0.016, &mut view);
        let after_one = Vec3::from_array(space::to_game(view.translation));
        assert!(view.translation.distance(start) < 30.0);
        assert!(after_one.x > pelvis[0] - CRASH_CAM_ARM + 10.0);
        // After ~1 s the camera settles behind (-X) and above (+Z) the pelvis at 3.5-5 m.
        for _ in 0..80 {
            cam.update(&mut phys, pelvis, &[], 0.016, &mut view);
        }
        let settled = Vec3::from_array(space::to_game(view.translation));
        let offset = settled - Vec3::from_array(pelvis);
        let dist_m = offset.length() / 70.0;
        assert!((3.5..=5.0).contains(&dist_m), "distance {dist_m:.2} m");
        assert!(offset.x < -200.0 && offset.z > 80.0, "{offset:?}");
        let to_pelvis = (space::to_bevy(pelvis) - view.translation).normalize();
        assert!((view.rotation * Vec3::NEG_Z).dot(to_pelvis) > 0.999);
    }

    #[test]
    fn crash_camera_leaves_the_riders_eyes_in_one_cut() {
        let mut phys = PhysState::default();
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        let mut cam = CrashCamera::new(&crash);
        let pelvis = [0.0, 0.0, 40.0];
        let mut view = Transform::from_translation(space::to_bevy([10.0, 0.0, 90.0]));
        cam.update(&mut phys, pelvis, &[], 0.016, &mut view);
        let first = Vec3::from_array(space::to_game(view.translation));
        assert!(first.x < -200.0, "{first:?}");
        cam.update(&mut phys, pelvis, &[], 0.016, &mut view);
        assert!(Vec3::from_array(space::to_game(view.translation)).distance(first) < 2.0);
        // Thrown on at speed, the rider stays near the middle of the picture.
        for i in 1..=30 {
            let at = [20.0 * i as f32, 0.0, 40.0 + 6.0 * i as f32];
            cam.update(&mut phys, at, &[], 0.016, &mut view);
            let to = (space::to_bevy(at) - view.translation).normalize();
            assert!((view.rotation * Vec3::NEG_Z).angle_between(to) < CRASH_CAM_OFF_MOST + 0.01, "{i}");
        }
    }

    #[test]
    fn crash_camera_holds_through_a_picture_with_the_rider_elsewhere() {
        let mut phys = PhysState::default();
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        let mut cam = CrashCamera::new(&crash);
        let mut view = Transform::from_translation(space::to_bevy([-280.0, 0.0, 120.0]));
        let mut last = view;
        for i in 0..200 {
            let pelvis = if i > 100 && i % 2 == 0 { [0.0, 600.0, 300.0] } else { [0.0, 0.0, 20.0] };
            cam.update(&mut phys, pelvis, &[], [0.007, 0.016, 0.033][i % 3], &mut view);
            if i > 100 {
                assert!(view.translation.distance(last.translation) < 0.02, "{i}: a step");
                assert!(view.rotation.angle_between(last.rotation) < 0.5_f32.to_radians(), "{i}: a turn");
            }
            last = view;
        }
    }

    #[test]
    fn crash_camera_sphere_casts_walls_and_ignores_downed_chassis() {
        let mut phys = PhysState::default();
        let chassis_id = RIDE_IDS.start;
        // Downed bike chassis directly along the rear arm must not pull the camera in.
        assert!(phys.world.add_kinematic_box(chassis_id, [-100.0, 0.0, 60.0], HALF));
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: Some(chassis_id),
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        let pelvis = [0.0, 0.0, 20.0];
        let mut cam = CrashCamera::new(&crash);
        let mut view = Transform::from_translation(space::to_bevy([-280.0, 0.0, 125.0]));
        for _ in 0..40 {
            cam.update(&mut phys, pelvis, &[], 0.016, &mut view);
        }
        let clear = Vec3::from_array(space::to_game(view.translation));
        assert!(clear.x < -270.0, "chassis ignored: {clear:?}");
        // A wall behind the throw direction: the camera comes in front of it or goes over it, keeping its distance.
        assert!(phys.world.add_static_box(501, [-145.0, 0.0, 80.0], [5.0, 80.0, 100.0]));
        for _ in 0..90 {
            cam.update(&mut phys, pelvis, &[], 0.016, &mut view);
        }
        let held = Vec3::from_array(space::to_game(view.translation));
        assert!(held.x > -135.0 || held.z > 185.0, "clear of the wall: {held:?}");
        assert!(held.distance(Vec3::from_array(pelvis)) > 100.0, "not on the rider: {held:?}");
    }

    /// A rider rocking against a car, so that the arm is blocked one frame and clear the next: the camera takes one
    /// place and stays, and never steps.
    #[test]
    fn crash_camera_does_not_swap_places_against_a_car() {
        let mut phys = PhysState::default();
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        let car = CameraBlock { center: Vec3::new(-150.0, 0.0, 50.0), rot: Quat::IDENTITY, half: Vec3::new(40.0, 80.0, 50.0) };
        for dt in [0.007_f32, 0.016, 0.033] {
            let mut cam = CrashCamera::new(&crash);
            let mut view = Transform::from_translation(space::to_bevy([-280.0, 0.0, 120.0]));
            let mut last = view.translation;
            for i in 0..(3.0 / dt) as usize {
                // The car is there one frame and a hand's width aside the next.
                let aside = if i % 2 == 0 { 0.0 } else { 200.0 };
                let blocks = [CameraBlock { center: car.center + Vec3::Y * aside, ..car }];
                cam.update(&mut phys, [0.0, 0.0, 20.0], &blocks, dt, &mut view);
                if i as f32 * dt > 2.0 {
                    let step = view.translation.distance(last);
                    assert!(step < 120.0 * dt + 1.0, "{dt}: a step of {step} at {i}");
                }
                last = view.translation;
            }
        }
    }

    #[test]
    fn crash_camera_goes_over_its_own_wreck_without_a_step() {
        let mut phys = PhysState::default();
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        // A wreck standing higher than the camera's usual place.
        let wreck = |x: f32| CameraBlock { center: Vec3::new(x, 0.0, 100.0), rot: Quat::IDENTITY, half: Vec3::new(40.0, 28.0, 100.0) };
        let mut cam = CrashCamera::new(&crash);
        let mut view = Transform::from_translation(space::to_bevy([-60.0, 0.0, 110.0]));
        let mut last: Option<Vec3> = None;
        // The wreck slides along under the camera's place.
        for i in 0..240 {
            let lies = wreck(200.0 - i as f32 * 2.0);
            cam.wreck = Some(lies);
            cam.update(&mut phys, [0.0, 0.0, 20.0], &[], 0.016, &mut view);
            let eye = Vec3::from_array(space::to_game(view.translation));
            assert!(!lies.holds(eye, CRASH_CAM_RADIUS), "frame {i}: inside the wreck at {eye:?}");
            if i > 60 {
                assert!(eye.distance(last.unwrap()) < 10.0, "frame {i}: a step from {last:?} to {eye:?}");
            }
            last = Some(eye);
        }
    }

    #[test]
    fn crash_camera_stays_out_of_a_car_up_to_its_roof() {
        let mut phys = PhysState::default();
        let crash = RideCrash {
            pose: RidePose::default(),
            root: Entity::PLACEHOLDER,
            pivot: [0.0; 3],
            angvel: [0.0; 3],
            chassis: None,
            push_dir: [1.0, 0.0, 0.0],
            throw_dir: [1.0, 0.0],
        };
        // A car behind the rider, no physics body at all, its roof at 100.
        let car = CameraBlock { center: Vec3::new(-150.0, 0.0, 50.0), rot: Quat::IDENTITY, half: Vec3::new(60.0, 80.0, 50.0) };
        for pelvis in [[0.0, 0.0, 20.0], [-150.0, 0.0, 40.0]] {
            let mut cam = CrashCamera::new(&crash);
            let mut view = Transform::from_translation(space::to_bevy([-280.0, 0.0, 60.0]));
            for _ in 0..60 {
                cam.update(&mut phys, pelvis, &[car], 0.016, &mut view);
                let eye = Vec3::from_array(space::to_game(view.translation));
                assert!(!car.holds(eye, 0.0), "inside the car at {eye:?} for a rider at {pelvis:?}");
            }
        }
    }

    /// A rider thrown fast over a crest and down a steep slope: the camera trails over the crest, where the ground
    /// comes up at it faster than the lift, and still never goes in.
    #[test]
    fn crash_camera_never_goes_into_the_ground_behind_a_crest() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        let (half_len, half_z) = (2500.0, 20.0);
        let slab = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: fnv_phys::layers::STATIC,
            mass: 10.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [half_len, 600.0, half_z] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        for (deg, speed) in [(35.0_f32, 700.0), (40.0, 1200.0), (50.0, 2000.0)] {
            // Level ground up to x = 0, and the slope down from there.
            let (sn, cs) = (-deg).to_radians().sin_cos();
            let mut phys = PhysState::default();
            for (form_id, position, rotation) in [
                (901, [-half_len, 0.0, -half_z], [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
                (
                    902,
                    [half_len * cs + half_z * sn, 0.0, half_len * sn - half_z * cs],
                    [cs, 0.0, -sn, 0.0, 1.0, 0.0, sn, 0.0, cs],
                ),
            ] {
                let pose = fnv_phys::RefPose { form_id, position, rotation, scale: 1.0 };
                assert_eq!(phys.world.add_ref(&pose, std::slice::from_ref(&slab)).colliders, 1);
            }
            let ground = |x: f32| x.max(0.0) * sn / cs;
            let crash = RideCrash {
                pose: RidePose::default(),
                root: Entity::PLACEHOLDER,
                pivot: [0.0; 3],
                angvel: [0.0; 3],
                chassis: None,
                push_dir: [1.0, 0.0, 0.0],
                throw_dir: [1.0, 0.0],
            };
            for dt in [0.007_f32, 0.016, 0.033] {
                let mut cam = CrashCamera::new(&crash);
                let mut view = Transform::from_translation(space::to_bevy([-280.0, 0.0, 120.0]));
                for i in 1..=(1.5 / dt) as usize {
                    let x = speed * dt * i as f32;
                    cam.update(&mut phys, [x, 0.0, ground(x) + 15.0], &[], dt, &mut view);
                    let eye = Vec3::from_array(space::to_game(view.translation));
                    let over = eye.z - ground(eye.x);
                    assert!(over > CRASH_CAM_RADIUS - 0.5, "{deg} deg, {speed}, {dt}: {over} over the ground at {i}");
                }
            }
        }
    }

    #[test]
    fn bike_surface_samples_box_mesh_height_and_half_width() {
        let box_mesh = Mesh::from(Cuboid::new(1.8, 0.80, 0.36));
        let surface = BikeSurface::from_mesh(
            &box_mesh,
            Affine3A::from_translation(Vec3::new(0.0, 0.40, 0.0)),
        )
        .expect("box surface");
        for x in [-0.7, -0.25, 0.0, 0.4, 0.8] {
            let h = surface.top_y(x).expect("inside x range");
            assert!((h - 0.80).abs() < 1e-4, "x={x} h={h}");
            let hw = surface.half_width(x);
            assert!((hw - 0.18).abs() < 1e-4, "x={x} hw={hw}");
            assert!((surface.half_width_at(x, 0.50, 0.07) - 0.18).abs() < 1e-4);
            assert_eq!(surface.half_width_at(x, 0.91, 0.07), 0.0);
        }
        assert!(surface.top_y(1.2).is_none());
        assert_eq!(surface.half_width(1.2), 0.0);
    }

    #[test]
    fn mount_samples_ride_mesh_surface_excluding_steer() {
        let mut world = World::new();
        world.init_resource::<RideToggle>();
        world.init_resource::<PlayerControl>();
        world.init_resource::<PlayerSeat>();
        world.init_resource::<PhysState>();
        world.init_resource::<Assets<Mesh>>();
        world.insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 50.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        });

        let body_handle = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(1.8, 0.80, 0.36)));
        let bar_handle = world
            .resource_mut::<Assets<Mesh>>()
            .add(Mesh::from(Cuboid::new(0.2, 0.20, 0.90)));

        let root = world
            .spawn((
                Transform::from_xyz(100.0, 0.0, 0.0).with_scale(Vec3::splat(70.0)),
                Visibility::Inherited,
            ))
            .id();
        let rider = world
            .spawn((Transform::from_xyz(-0.25, 0.80, 0.0), ChildOf(root)))
            .id();
        let body_node = world
            .spawn((Transform::from_xyz(0.0, 0.40, 0.0), ChildOf(root)))
            .id();
        world.spawn((Mesh3d(body_handle), Transform::IDENTITY, ChildOf(body_node)));
        let steer = world
            .spawn((Transform::from_xyz(0.45, 1.10, 0.0), ChildOf(root)))
            .id();
        world.spawn((Mesh3d(bar_handle), Transform::IDENTITY, ChildOf(steer)));

        world.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: Some(steer),
            grip_l: None,
            grip_r: None,
            peg_l: None,
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });

        assert_eq!(console_reply(&mut world, "mount".into()), "bike: mounted");
        let ride = world.resource::<RideToggle>();
        let surface = ride.surface().expect("surface sampled at mount");
        let top = surface.top_y(0.0).expect("centreline top");
        assert!((top - 0.80).abs() < 1e-4, "top={top}");
        assert!((surface.half_width(0.0) - 0.18).abs() < 1e-4);
        assert!((surface.half_width(0.45) - 0.18).abs() < 1e-4);
        let pose = ride.pose().expect("ride pose");
        assert!(pose.bike_origin.distance(Vec3::new(100.0, 0.0, 0.0)) < 1e-4);
    }

    #[test]
    fn downed_bike_stops_slide_and_tip_at_ragdoll() {
        use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use std::sync::Arc;
        let mut phys = PhysState::default();
        let make_rag = |pos: [f32; 3]| {
            let body = RagdollBody {
                object: CollisionObject {
                    node: Some("Bip01 Pelvis".into()),
                    node_block: 0,
                    node_transform: Iso::IDENTITY,
                    body_transform: Iso::IDENTITY,
                    motion: Motion::Dynamic,
                    layer: fnv_phys::layers::BIPED,
                    mass: 15.0,
                    friction: 0.5,
                    restitution: 0.0,
                    shape: Shape::Capsule {
                        a: [0.0, 0.0, -7.0],
                        b: [0.0, 0.0, 7.0],
                        radius: 7.0,
                    }
                    .into(),
                    shell: 0.0,
                    material: None,
                    wind: false,
                },
                linear_damping: 0.0,
                angular_damping: 0.0,
                stored: Iso::IDENTITY,
                unit: 7.0,
                inertia: None,
            };
            let rag = Arc::new(Ragdoll {
                bodies: vec![body],
                joints: vec![],
                problems: vec![],
            });
            let node = Iso {
                translation: pos,
                rotation: Iso::IDENTITY.rotation,
            };
            (rag, node)
        };
        // Ragdoll lying directly ahead of the sliding bike (bike front at x = +77 u).
        let (rag, node) = make_rag([95.0, 0.0, 20.0]);
        phys.world.add_ragdoll(&fnv_phys::RagdollStart {
            form_id: FormId::PLAYER_REF.0,
            ragdoll: &rag,
            scale: 1.0,
            nodes: &[node],
            velocity: [0.0; 3],
            parts: &[],
            asleep: false,
        });
        let mut pos = Vec3::ZERO;
        let mut speed = 600.0;
        let mut slip = 0.0;
        constrain_downed_slide(
            &mut phys,
            DownedPose { pos: Vec3::ZERO, yaw: 0.0, pitch: 0.0, lean: 0.0 },
            &mut pos,
            &mut speed,
            &mut slip,
            None,
            0.05,
        );
        // Bike front (77) + pos.x must stay short of ragdoll edge (95 - 7 = 88).
        assert!(pos.x < 11.0, "bike slid into ragdoll: pos={pos:?}");

        // Ragdoll lying to the left (+Y) of the bike under its tipping arc: tip must stop before contact.
        let (rag2, node2) = make_rag([31.5, 42.0, 20.0]);
        phys.world.add_ragdoll(&fnv_phys::RagdollStart {
            form_id: FormId::PLAYER_REF.0,
            ragdoll: &rag2,
            scale: 1.0,
            nodes: &[node2],
            velocity: [0.0; 3],
            parts: &[],
            asleep: false,
        });
        let mut bike = DownedBike {
            pos: Vec3::ZERO,
            yaw: 0.0,
            speed: 0.0,
            slip: 0.0,
            start_lean: 0.0,
            target_lean: TIP_ANGLE,
            tip_elapsed: TIP_TIME,
            suspension: Suspension {
                comp: SAG,
                ..default()
            },
            spin: 0.0,
            wheel_speed: 0.0,
            wheels: [None, None],
            steering: None,
        };
        let outcome = sweep_downed_tip(&mut phys, &mut bike, 0.0, TIP_TIME, None);
        assert_eq!(outcome, TipOutcome::BlockedRagdoll);
        assert!(bike.lean() < TIP_ANGLE, "bike tipped through ragdoll: {}", bike.lean());
    }

    #[test]
    fn riderless_bike_tips_only_with_its_middle_past_an_edge() {
        let half = AXLE_OFFSET;
        let flat = [Some(0.0); 2];
        // On the ground, or bridging a gap on both axles: stays.
        assert_eq!(overhang_side(flat, Some(0.0), 0.0, 0.0, half), 0.0);
        assert_eq!(overhang_side(flat, None, 0.0, 0.0, half), 0.0);
        // Middle over the edge, only one axle held: tips toward the hanging end.
        assert_eq!(overhang_side([None, Some(0.0)], None, 0.0, 0.0, half), 1.0);
        assert_eq!(overhang_side([Some(0.0), None], None, 0.0, 0.0, half), -1.0);
        // Ground far below counts as none.
        assert_eq!(overhang_side([Some(-200.0), Some(0.0)], Some(-200.0), 0.0, 0.0, half), 1.0);
        // Middle still over the rock: the bike rests on it.
        assert_eq!(overhang_side([None, Some(0.0)], Some(0.0), 0.0, 0.0, half), 0.0);
        // Fully airborne: falls, does not tip.
        assert_eq!(overhang_side([None; 2], None, 0.0, 0.0, half), 0.0);
    }

    #[test]
    fn steep_ground_slides_a_downed_bike_and_tips_a_parked_one() {
        let g = 686.0;
        let ground = |deg: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            Vec3::new(-s, 0.0, c) // rising toward +X: downhill is -X
        };
        assert_eq!(slope_slide_accel(Vec3::Z, g), Vec3::ZERO);
        assert_eq!(slope_slide_accel(ground(30.0), g), Vec3::ZERO);
        let steep = slope_slide_accel(ground(50.0), g);
        assert!(steep.x < -50.0 && steep.y.abs() < 1e-3 && steep.z == 0.0, "{steep:?}");
        assert!(slope_slide_accel(ground(60.0), g).x < steep.x, "steeper slides faster");
        assert!(stand_holds(Vec3::Z) && stand_holds(ground(25.0)));
        assert!(!stand_holds(ground(35.0)));
        // Falls toward the downhill side: a slope falling to the bike's left (+Y at yaw 0).
        assert_eq!(fall_side(0.0, Vec3::new(0.0, 0.5, 0.8), -1.0), 1.0);
        assert_eq!(fall_side(0.0, Vec3::new(0.0, -0.5, 0.8), 1.0), -1.0);
        assert_eq!(fall_side(0.0, ground(40.0), -1.0), -1.0, "straight downhill: fallback");
    }

    /// A ride world without the plugin: physics with `boxes` (form id, centre, half extents)
    /// and a bike root at game `pos`, yaw 0. Step it with [`tick_riderless`].
    fn bare_bike_world(boxes: &[(u32, [f32; 3], [f32; 3])], pos: Vec3) -> (World, Entity) {
        let mut world = World::new();
        world.init_resource::<RideToggle>();
        world.init_resource::<Time<Fixed>>();
        world.init_resource::<PhysState>();
        for &(id, center, half) in boxes {
            assert!(world.resource_mut::<PhysState>().world.add_static_box(id, center, half));
        }
        let root = world
            .spawn((
                Transform::from_translation(space::to_bevy(pos.to_array())),
                Visibility::Inherited,
            ))
            .id();
        let rider = world.spawn((Transform::default(), ChildOf(root))).id();
        world.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: None,
            grip_l: None,
            grip_r: None,
            peg_l: None,
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });
        (world, root)
    }

    fn tick_riderless(world: &mut World) {
        world
            .resource_mut::<Time<Fixed>>()
            .advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        world.run_system_cached(step_parked).unwrap();
        world.run_system_cached(step_downed).unwrap();
    }

    fn bike_game_pos(world: &World, root: Entity) -> Vec3 {
        Vec3::from_array(space::to_game(world.get::<Transform>(root).unwrap().translation))
    }

    /// Floor at z = 0 and a 200-unit shelf over x < 0, its edge at x = 0.
    const LEDGE_BOXES: [(u32, [f32; 3], [f32; 3]); 2] = [
        (900, [0.0, 0.0, -5.0], [2000.0, 2000.0, 5.0]),
        (901, [-300.0, 0.0, 100.0], [300.0, 300.0, 100.0]),
    ];

    /// Steps until the bike is neither parked nor downed (at rest) or `ticks` run out;
    /// returns the highest z seen.
    fn run_until_rest(world: &mut World, root: Entity, ticks: usize) -> f32 {
        let mut top = f32::MIN;
        for _ in 0..ticks {
            tick_riderless(world);
            top = top.max(bike_game_pos(world, root).z);
            let ride = world.resource::<RideToggle>();
            if !ride.downed.contains_key(&root) && !ride.parked.contains_key(&root) {
                break;
            }
        }
        top
    }

    #[test]
    fn downed_bike_slid_off_a_ledge_falls_and_rests_on_the_ground_below() {
        // It stops with its middle past the edge and only the rear axle on the shelf: before
        // the fix it settled there, hanging level off the shelf (owner's "kite").
        let start = Vec3::new(-60.0, 0.0, 200.0);
        let (mut world, root) = bare_bike_world(&LEDGE_BOXES, start);
        world.resource_mut::<RideToggle>().downed.insert(
            root,
            DownedBike {
                pos: start,
                yaw: 0.0,
                speed: 300.0,
                slip: 0.0,
                start_lean: TIP_ANGLE,
                target_lean: TIP_ANGLE,
                tip_elapsed: TIP_TIME,
                suspension: Suspension {
                    comp: SAG,
                    ..default()
                },
                spin: 0.0,
                wheel_speed: 0.0,
                wheels: [None, None],
                steering: None,
            },
        );
        let top = run_until_rest(&mut world, root, 300);
        let end = bike_game_pos(&world, root);
        assert!(
            !world.resource::<RideToggle>().downed.contains_key(&root),
            "the bike must come to rest within 5 s: at {end:?}"
        );
        assert!(top <= start.z + 5.0, "the bike must never rise off the shelf: top z {top:.1}");
        assert!(end.z.abs() < 20.0, "rests on the floor, not off the shelf's edge: {end:?}");
        assert!(end.x > 0.0, "went over the edge side: {end:?}");
    }

    #[test]
    fn wobble_to_the_right_is_kept_when_a_wall_throws_either_driver() {
        let mut wobble = Wobble::default();
        wobble.hit(400.0, [100.0, 400.0], false);
        for _ in 0..12 {
            assert!(!wobble.step(0.0, 1.0, 1500.0, false, 1.0 / 60.0));
        }
        assert!(wobble.lean() < -0.1);
        let wall = (500, [102.0, 0.0, 50.0], [2.0, 100.0, 50.0]);
        let (mut app, root) = air_test_scene();
        let w = app.world_mut();
        assert!(w.resource_mut::<PhysState>().world.add_static_box(wall.0, wall.1, wall.2));
        let mut ride = w.resource_mut::<RideToggle>();
        ride.set_wobble([100.0, 400.0]);
        let m = ride.mounted.as_mut().unwrap();
        m.speed = 1500.0;
        m.wobble = wobble;
        step_air_scene(w, default());
        let down = &w.resource::<RideToggle>().downed[&root];
        assert!(down.start_lean < -0.1 && down.target_lean < 0.0);

        let (mut world, root) = bare_bike_world(&[LEDGE_BOXES[0], wall], Vec3::ZERO);
        let mut ride = world.resource_mut::<RideToggle>();
        ride.set_wobble([100.0, 400.0]);
        ride.parked.insert(root, Suspension::default());
        assert!(ride.reserve_driver(root, 42));
        let remote = ride.remote_bikes.get_mut(&root).unwrap();
        remote.speed = 1500.0;
        remote.wobble = wobble;
        guest_steers(&mut world, root, 0.0, false);
        let down = &world.resource::<RideToggle>().downed[&root];
        assert!(down.start_lean < -0.1 && down.target_lean < 0.0);
    }

    #[test]
    fn a_bike_just_got_off_goes_onto_its_stand_from_the_lean_it_had_with_the_bars() {
        let (mut world, root) = bare_bike_world(&LEDGE_BOXES[..1], Vec3::ZERO);
        let left = Quat::from_rotation_y(0.18);
        let bar = world.spawn(Transform::from_rotation(left)).id();
        let lean = 6_f32.to_radians();
        world.resource_mut::<RideToggle>().parked.insert(
            root,
            Suspension {
                stand_lean: lean,
                settle: Some(Settle::new(lean)),
                bars: Some((bar, left, Quat::IDENTITY)),
                ..default()
            },
        );
        let mut last = lean;
        for tick in 0..48 {
            tick_riderless(&mut world);
            let now = world.resource::<RideToggle>().parked[&root].stand_lean;
            assert!(now >= last - 1e-6, "never back toward upright: tick {tick}, {now} after {last}");
            assert!(now - last < 0.4_f32.to_radians(), "no jump: tick {tick}, {now} after {last}");
            last = now;
            if tick == 17 {
                assert!(now > lean && now < STAND_LEAN, "half way at 0.3 s: {now}");
                let turn = world.get::<Transform>(bar).unwrap().rotation.angle_between(Quat::IDENTITY);
                assert!(turn > 0.05 && turn < 0.13, "bars coming straight: {turn}");
            }
        }
        assert!((last - STAND_LEAN).abs() < 1e-5, "on the stand: {last}");
        assert!(world.get::<Transform>(bar).unwrap().rotation.angle_between(Quat::IDENTITY) < 1e-3);
        let parked = &world.resource::<RideToggle>().parked[&root];
        assert!(parked.settle.is_none() && parked.bars.is_none());
    }

    /// How far the bike is drawn over to its left, radians.
    fn drawn_left(world: &World, root: Entity) -> f32 {
        let turn = world.get::<Transform>(root).unwrap().rotation;
        let left = (turn * Vec3::X).cross(Vec3::Y).normalize() * -1.0;
        (turn * Vec3::Y).dot(left).asin()
    }

    fn guest_steers(world: &mut World, root: Entity, steer: f32, brake: bool) {
        world.resource_mut::<RideToggle>().drive_remote(root, if brake { 0.0 } else { 1.0 }, steer, 0.0, brake);
        tick_riderless(world);
    }

    #[test]
    fn remote_modes_are_independent_and_ignore_brief_contact_changes() {
        let data = br#"{"accel":0.51,"both":[0.9,840],"single":[0.6,730],"pitch_rad":0.15,"delay_s":0.2}"#;
        let model = RemoteHandling::decode(data).unwrap();
        assert!(RemoteHandling::decode(br#"{"accel":9,"both":[1,2],"single":[1,2],"pitch_rad":0,"delay_s":0}"#).is_none());
        let base = handling();
        let mut a = WheelMode::default();
        let mut b = WheelMode::default();
        let mut bike = Suspension { pitch: 0.3, comp: [1.0, 1.0], ..default() };
        let step = |mode: &mut WheelMode, bike: &Suspension| mode.resolve(base, Some(&model), bike, 0.1);
        assert_eq!(step(&mut a, &bike).turn_g, 0.9);
        bike.comp[0] = 0.0;
        assert_eq!(step(&mut a, &bike).turn_g, 0.9);
        assert_eq!(step(&mut b, &bike).turn_g, 0.6, "a new driver samples immediately");
        bike.comp = [1.0, 1.0];
        step(&mut a, &bike);
        bike.comp[1] = 0.0;
        bike.pitch = -0.3;
        assert_eq!(step(&mut a, &bike).turn_g, 0.9);
        let up = step(&mut a, &bike);
        assert_eq!((up.accel, up.turn_g, up.turn_speed, up.fall), (0.51, 0.6, 730.0, base.fall));
        bike.comp = [0.0; 2];
        assert_eq!(step(&mut a, &bike).turn_g, 0.6);
        assert_eq!(step(&mut a, &bike).turn_g, 0.9);
        assert_eq!(a.resolve(base, None, &bike, 0.1), base);
        assert_eq!(b.single, Some(true));
    }

    #[test]
    fn remote_wheelie_matches_one_local_bank_step_without_changing_the_host() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        let model = RemoteHandling { accel: 0.51, both: [0.9, 840.0], single: [0.6, 730.0], pitch_rad: 0.15, delay_s: 0.2 };
        world.entity_mut(root).insert(model);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        tick_riderless(&mut world);
        let base = handling();
        {
            let mut ride = world.resource_mut::<RideToggle>();
            ride.handling = base;
            assert!(ride.reserve_driver(root, 42));
            ride.remote_bikes.get_mut(&root).unwrap().speed = 500.0;
            let bike = ride.parked.get_mut(&root).unwrap();
            bike.pitch = 0.32;
            bike.pitch_mode = PitchMode::Wheelie;
            bike.comp = [0.0, bike.sag(1)];
            assert!(bike.is_up());
        }
        let gravity = world.resource::<PhysState>().world.params.gravity;
        let dt = world.resource::<Time<Fixed>>().delta_secs();
        let mut local = Bank { handling: RideHandling { accel: model.accel, turn_g: 0.6, turn_speed: 730.0, ..base }, ..default() };
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 500.0);
        let controls = RideControls { gas: 1.0, steer: 0.6, ..default() };
        local.integrate_scaled(gravity, &mut pos, &mut yaw, &mut speed, RideStep::new(controls, false, true, DEFAULT_TOP_SPEED, dt));
        guest_steers(&mut world, root, controls.steer, false);
        let ride = world.resource::<RideToggle>();
        let guest = &ride.remote_bikes[&root];
        assert_eq!(ride.handling, base);
        assert_eq!(guest.bank.handling, local.handling);
        assert!((guest.speed - speed).abs() < 1e-3);
        assert!((guest.yaw.unwrap() - yaw).abs() < 1e-5);
        assert!((guest.bank.angle - local.angle).abs() < 1e-5);
        assert!((guest.bank.velocity - local.velocity).abs() < 1e-5);
    }

    /// The console's launch takes a player's number and finds the bike that player drives.
    #[test]
    fn the_launch_console_line_names_a_player() {
        let (mut app, root, _bridge) = guest_at_bars();
        let world = app.world_mut();
        let nobody = |n: u8| format!("bike: player {n} drives no bike that this game moves");
        assert_eq!(console_reply(world, "launch 200 380 1".into()), nobody(1), "no players known");
        let bridge = crate::codemod_p4b::Phase4bBridge::default();
        bridge.set_players([(1, 42), (2, 43)].into(), default(), false);
        world.insert_resource(bridge);
        assert_eq!(console_reply(world, "launch 200 380 2".into()), nobody(2));
        for bad in ["launch 200 380 friend", "launch 200 -1 1", "launch 200", "launch 200 380 1 1"] {
            assert_eq!(console_reply(world, bad.into()), LAUNCH_USAGE, "{bad}");
        }
        let before = bike_game_pos(world, root);
        let reply = console_reply(world, "launch 200 380 1".into());
        assert!(reply.contains("launched player 1"), "{reply}");
        world.flush();
        assert!(bike_game_pos(world, root).z > before.z + 1.0, "clear of the ground");
        let ride = world.resource::<RideToggle>();
        assert_eq!((ride.remote_bikes[&root].speed, ride.parked[&root].vz), (200.0, 380.0));
        assert!(ride.parked[&root].airborne() && ride.mounted.is_none());
    }

    /// Launched, the bike a friend drives flies on the host by the host's own steps.
    #[test]
    fn the_host_launches_the_bike_a_friend_drives() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        tick_riderless(&mut world);
        assert!(world.resource_mut::<RideToggle>().launch_remote(42, 200.0, 380.0).is_none(), "nobody drives it");
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
        for _ in 0..60 {
            guest_steers(&mut world, root, 0.0, true);
        }
        let ground = bike_game_pos(&world, root);
        let (bike, lift) = world.resource_mut::<RideToggle>().launch_remote(42, 200.0, 380.0).unwrap();
        assert_eq!(bike, root);
        world.get_mut::<Transform>(root).unwrap().translation.y += lift;
        let mut top = ground.z;
        for _ in 0..30 {
            guest_steers(&mut world, root, 0.0, false);
            top = top.max(bike_game_pos(&world, root).z);
        }
        assert!(top > ground.z + 40.0, "{top} over {}", ground.z);
        assert!(bike_game_pos(&world, root).x > ground.x + 50.0);
        assert!(world.resource::<RideToggle>().mounted.is_none());
    }

    #[test]
    fn a_guests_bike_with_no_road_under_it_waits_without_its_wobble() {
        let (mut world, root) = bare_bike_world(&[], Vec3::ZERO);
        let mut ride = world.resource_mut::<RideToggle>();
        ride.parked.insert(root, Suspension::default());
        assert!(ride.reserve_driver(root, 42));
        let mut shaken = Wobble::default();
        shaken.hit(400.0, [100.0, 400.0], true);
        shaken.step(0.0, 1.0, 900.0, false, 0.04);
        assert!(shaken.bars() > 0.04);
        ride.remote_bikes.get_mut(&root).unwrap().wobble = shaken;
        guest_steers(&mut world, root, 0.0, false);
        let bike = &world.resource::<RideToggle>().remote_bikes[&root];
        assert_eq!((bike.speed, bike.wobble.bars(), bike.wobble.lean()), (0.0, 0.0, 0.0));
    }

    #[test]
    fn wobble_requires_clear_road_between_impacts() {
        let mut w = Wobble::default();
        let limits = [100.0, 400.0];
        let dt = 1.0 / 60.0;
        let hit = |object| WallHit {
            owner: Some(fnv_phys::Owner::Ref { form_id: 42, object, layer: 0 }),
            fraction: 0.0, point: [0.0; 3], normal: [0.0, 1.0, 0.0],
        };
        for i in 0..360 {
            let sweep = match i % 6 {
                1 => Sweep::Idle,
                2 => Sweep::Clear(0.1),
                3 => Sweep::Loose(0.0, 300.0, LOOSE_THROWS, hit(1)),
                _ => Sweep::Hit(0.0, 300.0, hit(0)),
            };
            sweep.wobble(&mut w, 300.0, limits, 0.0, dt);
            assert!(!w.step(0.0, 1.0, if i < 180 { 900.0 } else { 0.0 }, false, dt));
            if i == 4 {
                assert!(w.lean() > 0.0);
            }
        }
        assert_eq!((w.lean(), w.bars()), (0.0, 0.0));
        for _ in 0..18 {
            Sweep::Clear(10.0).wobble(&mut w, 0.0, limits, 0.0, dt);
        }
        Sweep::Hit(0.0, 300.0, hit(0)).wobble(&mut w, 300.0, limits, 0.0, dt);
        assert!(!w.step(0.0, 1.0, 900.0, false, dt));
        assert!(w.lean() > 0.0);
    }

    #[test]
    fn a_bike_another_player_drives_lifts_its_wheel_when_they_lean_back() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        tick_riderless(&mut world);
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
        let highest = |world: &mut World| {
            (0..60).fold(0.0_f32, |most, _| {
                guest_steers(world, root, 0.0, false);
                most.max((world.get::<Transform>(root).unwrap().rotation * Vec3::X).y.asin())
            })
        };
        let gas = highest(&mut world);
        assert!(gas < 0.1, "both wheels down on the gas alone: {gas}");
        world.resource_mut::<RideToggle>().shift_remote(root, -1.0);
        let back = highest(&mut world);
        assert!(back > 0.35, "the front wheel came up: {back}");
        assert!(!world.resource::<RideToggle>().has_thrown_guests());
    }

    #[test]
    fn a_remote_sweep_queues_the_bystander_but_neither_rider() {
        use crate::vehicle_hits::{VehicleHitQueue, VehicleHitSource};
        let floor = [(900, [0., 0., -5.], [40000., 40000., 5.])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        world.init_resource::<VehicleHitQueue>();
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        tick_riderless(&mut world);
        let generation = {
            let mut ride = world.resource_mut::<RideToggle>();
            assert!(ride.reserve_driver(root, 42));
            ride.set_pillion(root, Some(43));
            let r = ride.remote_bikes.get_mut(&root).unwrap();
            r.speed = 900.;
            r.generation
        };
        for actor in [42, 43, 44] {
            world.resource_mut::<PhysState>().world.set_actor_volume(actor, fnv_phys::HitVolume {
                feet: [90., 0., 0.], radius: 20., height: 120., dead: false,
            });
        }
        tick_riderless(&mut world);
        let hits = &world.resource::<VehicleHitQueue>().pending;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].actor_id, 44);
        assert_eq!(hits[0].attacker, Some(FormId(42)));
        assert_eq!(hits[0].source, VehicleHitSource::RemoteBike(root, generation));
        assert!(hits[0].vehicle_vel_mps[0] > 0.);
    }

    #[test]
    fn remote_bike_recoil_belongs_to_one_reservation() {
        let mut ride = RideToggle::default();
        let root = Entity::PLACEHOLDER;
        ride.remote_bikes.insert(root, RemoteBike { actor: 42, generation: 3, speed: 800., ..default() });
        ride.remote_hit_response(root, 2, 0.5, 1.);
        assert_eq!(ride.remote_bikes[&root].speed, 800.);
        ride.remote_hit_response(root, 3, 0.5, 1.);
        assert_eq!(ride.remote_bikes[&root].speed, 400.);
        assert!(ride.remote_bikes[&root].bank.velocity > 0.);
    }

    #[test]
    fn remote_blast_overtaken_by_death_or_knockdown_spares_both_seats() {
        for died in [false, true] {
            let floor = [(900, [0., 0., -5.], [40000., 40000., 5.])];
            let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
            world.init_resource::<crate::combat::HitFeedback>();
            world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
            tick_riderless(&mut world);
            assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
            world.resource_mut::<RideToggle>().set_pillion(root, Some(43));
            tick_riderless(&mut world);
            crate::combat::queue_driver_knock(&mut world.resource_mut::<crate::combat::HitFeedback>(),
                FormId(42), console_knock(true, 1., 0., 375.));
            let mut script = ScriptState::over_no_plugins();
            let game = &mut script.rt.as_mut().unwrap().game;
            let at = game.time;
            let actor = game.extra.entry(FormId(42)).or_default();
            if died {
                actor.dead = true;
            } else {
                actor.knocked_out = Some(fnv_game::unconscious::KnockOut {
                    cause: fnv_game::unconscious::Cause::KnockedDown, at, facing_up: None,
                    left_up: None, held: false, rising: None, pushed: false, shove: None,
                });
            }
            world.insert_resource(script);
            tick_riderless(&mut world);
            let mut ride = world.resource_mut::<RideToggle>();
            assert!(ride.take_thrown_guests().is_empty());
            assert_eq!(ride.remote_driver(root), Some(42));
            assert_eq!(ride.pillion(root), Some(43));
            assert!(!ride.downed.contains_key(&root));
        }
    }

    #[test]
    fn remote_driver_knocks_use_the_live_generation_and_throw_both_seats() {
        for blast in [false, true] {
            let floor = [(900, [0., 0., -5.], [40000., 40000., 5.])];
            let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
            world.init_resource::<crate::combat::HitFeedback>();
            world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
            tick_riderless(&mut world);
            assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
            world.resource_mut::<RideToggle>().set_pillion(root, Some(43));
            tick_riderless(&mut world);
            // A blow left over from an earlier ride of the same driver on the same bike.
            let old = world.resource::<RideToggle>().remote_generation(root).unwrap();
            crate::combat::queue_driver_knock(&mut world.resource_mut::<crate::combat::HitFeedback>(),
                FormId(42), console_knock(false, 1., 0., 500.));
            assert!(world.resource::<crate::combat::HitFeedback>().remote_bike_knocks.contains_key(&(42, old)));
            world.resource_mut::<RideToggle>().release_driver(root);
            assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
            tick_riderless(&mut world);
            assert_ne!(world.resource::<RideToggle>().remote_generation(root).unwrap(), old);
            assert!(world.resource_mut::<RideToggle>().take_thrown_guests().is_empty());
            {
                let mut f = world.resource_mut::<crate::combat::HitFeedback>();
                let k = RideKnock {
                    kind: if blast { KnockKind::Explosion } else { KnockKind::Melee },
                    dir: [1., 0., 0.], force: 500., heavy: true, knockdown: true,
                    power_attack: !blast, blast: blast.then_some((200., 1.)),
                };
                crate::combat::queue_driver_knock(&mut f, FormId(43), k);
                assert!(f.remote_bike_knocks.is_empty());
                crate::combat::queue_driver_knock(&mut f, FormId(42), k);
                assert_eq!(f.remote_bike_knocks.len(), 1);
            }
            tick_riderless(&mut world);
            let mut ride = world.resource_mut::<RideToggle>();
            assert_eq!(ride.take_thrown_guests().iter().map(|t| t.actor).collect::<Vec<_>>(), [42, 43]);
        }
    }

    #[test]
    fn a_bike_another_player_drives_crashes_lies_down_and_is_stood_up_again() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::Z * 4000.0);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
        world.resource_mut::<RideToggle>().set_pillion(root, Some(43));
        for _ in 0..600 {
            guest_steers(&mut world, root, 0.0, false);
            if world.resource::<RideToggle>().has_thrown_guests() {
                break;
            }
        }
        let mut ride = world.resource_mut::<RideToggle>();
        let thrown = ride.take_thrown_guests();
        assert_eq!(thrown.iter().map(|t| (t.root, t.actor)).collect::<Vec<_>>(), [(root, 42), (root, 43)]);
        assert_eq!((thrown[0].velocity, thrown[0].spin), (thrown[1].velocity, thrown[1].spin), "as fast as the driver");
        ride.set_pillion(root, None);
        assert!(ride.remote_driver(root).is_none() && ride.downed.contains_key(&root));
        assert!(!ride.has_thrown_guests());

        for _ in 0..900 {
            tick_riderless(&mut world);
        }
        let turned = world.get::<Transform>(root).unwrap().rotation;
        assert!(drawn_left(&world, root).abs() > LYING_LEAN, "it lies there");
        let mut ride = world.resource_mut::<RideToggle>();
        assert!(ride.downed.is_empty() && !ride.reserve_driver(root, 42));
        assert!(ride.reserve_lying(root, 42, turned, None));
        let body = ride.rising_frame(root, bike_frame_from_rotation(turned)).expect("being stood up");
        assert!((body * Vec3::Z).z > 0.98, "the rider does not lie down with it: {body}");
        for _ in 0..180 {
            tick_riderless(&mut world);
        }
        assert!(drawn_left(&world, root).abs() < 0.2, "it stands again: {}", drawn_left(&world, root));
        let ride = world.resource::<RideToggle>();
        assert_eq!(ride.remote_driver(root), Some(42));
        assert!(!ride.has_thrown_guests());
        assert!(ride.rising_frame(root, Quat::IDENTITY).is_none(), "up");
    }

    #[test]
    fn on_a_guest_a_bike_that_lies_there_is_not_stood_up_between_two_poses() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        let lying = bike_rotation(0.7, 0.0, -TIP_ANGLE);
        world.get_mut::<Transform>(root).unwrap().rotation = lying;
        world.resource_mut::<RideToggle>().set_stand_up_elsewhere([root]);
        tick_riderless(&mut world);
        let turned = world.get::<Transform>(root).unwrap().rotation;
        assert!(turned.angle_between(lying) < 1e-3, "as the host has it: {turned}");
        world.resource_mut::<RideToggle>().set_stand_up_elsewhere([]);
        tick_riderless(&mut world);
        assert!(drawn_left(&world, root).abs() < 0.3, "on its stand again");
    }

    #[test]
    fn a_bikes_lean_is_read_right_whichever_way_it_faces() {
        for yaw in (-175..=180).step_by(5).map(|d| (d as f32).to_radians()) {
            for lean in [-TIP_ANGLE, -0.4, -STAND_LEAN, 0.0, STAND_LEAN, 0.4, TIP_ANGLE] {
                let turn = bike_rotation(yaw, 0.1, lean);
                let sent = bike_rotation_from_frame(bike_frame_from_rotation(turn));
                for turn in [turn, -turn, sent, -sent] {
                    let (.., read) = bike_angles(turn);
                    assert!((read - lean).abs() < 2e-3, "facing {yaw}: {read}, not {lean}");
                }
            }
            // On its stand it does not lie there, so whoever gets on leans with it.
            let root = Entity::PLACEHOLDER;
            let frame = bike_frame_from_rotation(bike_rotation(yaw, 0.0, STAND_LEAN));
            let mut ride = RideToggle::default();
            ride.follow_bikes_elsewhere([(root, false, frame)]);
            ride.follow_bikes_elsewhere([(root, true, frame)]);
            assert!(ride.rising_frame(root, frame).is_none(), "facing {yaw}");
        }
    }

    #[test]
    fn on_a_guest_whoever_stands_a_bike_up_stays_upright() {
        let root = Entity::PLACEHOLDER;
        let at = |lean: f32| bike_frame_from_rotation(bike_rotation(0.7, 0.1, lean));
        let mut ride = RideToggle::default();
        let mut body = |driven: bool, lean: f32| {
            ride.follow_bikes_elsewhere([(root, driven, at(lean))]);
            ride.rising_frame(root, at(lean))
        };
        assert!(body(true, -0.8).is_none(), "leant far into a turn it is only ridden");
        assert!(body(false, -TIP_ANGLE).is_none(), "nobody is at it");
        let mut last = body(true, -TIP_ANGLE).expect("being stood up");
        assert!(last.angle_between(at(-REST_BANK)) < 5e-3, "{last}");
        for i in 1..=100 {
            let lean = -TIP_ANGLE * (1.0 - i as f32 / 100.0);
            let now = body(true, lean).unwrap_or_else(|| at(lean));
            assert!(now.angle_between(last) < 0.03, "no jump at {lean}");
            last = now;
        }
        assert!(body(true, -0.8).is_none(), "up, and off into a turn");
    }

    #[test]
    fn a_bike_another_player_drives_tells_how_its_wheels_skid() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        tick_riderless(&mut world);
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
        for _ in 0..60 {
            guest_steers(&mut world, root, 0.0, false);
        }
        let told = |world: &World| world.resource::<RideToggle>().parts(root).open();
        let rolls = told(&world);
        assert!(rolls.wheels[..2].iter().all(|w| w.slip < 0.02 && w.speed > 1.0 && w.grounded), "{rolls:?}");
        guest_steers(&mut world, root, 0.0, true);
        let locked = told(&world);
        assert!(locked.wheels[1].slip > 0.9 && locked.wheels[0].slip < 0.02, "{locked:?}");

        // On a guest: the same wheels, on the ground under their hubs.
        let mut phys = world.remove_resource::<PhysState>().unwrap();
        let mut ride = world.resource_mut::<RideToggle>();
        ride.set_local_pillion(Some(root), None);
        let hubs = [Some(Vec3::new(50.0, 0.0, 23.0)), Some(Vec3::new(-50.0, 0.0, 23.0))];
        ride.feel_wheels(Some(&mut phys), root, hubs, &locked);
        assert!(ride.guest_wheels.iter().all(|w| w.grounded && w.point[2].abs() < 1.0), "{:?}", ride.guest_wheels);
        assert!(ride.guest_wheels[1].slip > 0.9 && !ride.guest_airborne);
        ride.feel_wheels(Some(&mut phys), root, hubs, &VehicleParts::default());
        assert!(ride.guest_airborne && ride.guest_wheels.iter().all(|w| !w.grounded));
        ride.set_local_pillion(None, None);
        assert!(!ride.guest_airborne);
    }

    #[test]
    fn a_guest_still_moves_the_bike_when_the_host_sits_behind() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        let mut ride = world.resource_mut::<RideToggle>();
        ride.parked.insert(root, Suspension::default());
        assert!(ride.reserve_driver(root, 42));
        ride.confirm_pillion_drivers(|bike, actor| (bike == root && actor == 42).then_some(7));
        assert_eq!(ride.remote_bikes[&root].pillion_token, Some(7));
        ride.set_pillion(root, Some(FormId::PLAYER_REF.0));
        ride.set_local_pillion(Some(root), None);
        for _ in 0..60 {
            guest_steers(&mut world, root, 0.0, false);
        }
        assert!(bike_game_pos(&world, root).x > 10.0);
        let mut ride = world.resource_mut::<RideToggle>();
        assert_eq!(ride.remote_driver(root), Some(42));
        assert!(ride.riding_pillion() && ride.lamp_driver_root().is_none());
        ride.release_driver(root);
        assert!(ride.reserve_driver(root, 43));
        assert_eq!(ride.remote_bikes[&root].pillion_token, None);
    }

    #[test]
    fn a_bike_another_player_drives_keeps_its_way_through_a_flip() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::Z * 4000.0);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
        {
            let mut ride = world.resource_mut::<RideToggle>();
            ride.remote_bikes.get_mut(&root).unwrap().speed = 600.0;
            ride.shift_remote(root, -1.0);
        }
        let (mut last, mut turned) = (bike_game_pos(&world, root), false);
        for tick in 0..60 {
            guest_steers(&mut world, root, 0.0, false);
            let now = bike_game_pos(&world, root);
            assert!(now.x > last.x + 5.0 && now.y.abs() < 1.0, "tick {tick}: {last} to {now}");
            last = now;
            turned |= (world.get::<Transform>(root).unwrap().rotation * Vec3::Y).y < 0.0;
        }
        assert!(turned, "it went upside down");
    }

    #[test]
    fn a_guests_flip_keeps_its_heading_when_the_drawn_root_moves() {
        use std::f32::consts::{PI, TAU};
        use std::time::Duration;

        for relaunch in [false, true] {
            let floor = [(900, [0.0, 0.0, -5.0], [4000.0, 4000.0, 5.0])];
            let (mut world, root) = bare_bike_world(&floor, Vec3::Z * 120.0);
            let mut time = Time::<Fixed>::from_duration(Duration::from_millis(10));
            time.accumulate_overstep(Duration::from_millis(5));
            world.insert_resource(time);
            let start = Quat::from_rotation_y(0.7);
            world.get_mut::<Transform>(root).unwrap().rotation = start;
            let mut ride = world.resource_mut::<RideToggle>();
            ride.parked.insert(root, Suspension::default());
            assert!(ride.reserve_driver(root, 42));
            ride.remote_bikes.get_mut(&root).unwrap().speed = 600.0;
            tick_riderless(&mut world);

            // Sample either side of inversion, then move only the interpolated position.
            world.resource_mut::<RideToggle>().parked.get_mut(&root).unwrap().pitch = PI - 0.1;
            tick_riderless(&mut world);
            world.run_system_cached(draw_between_steps).unwrap();
            world.run_system_cached(restore_step_pose).unwrap();
            world.resource_mut::<RideToggle>().parked.get_mut(&root).unwrap().pitch = PI + 0.1;
            tick_riderless(&mut world);
            world.run_system_cached(keep_step_pose).unwrap();
            world.run_system_cached(draw_between_steps).unwrap();
            let d = world.get::<DrawnSteps>(root).unwrap();
            assert_ne!(d.shown.rotation, d.cur.rotation);
            assert!((d.shown.rotation * Vec3::Y).y < -0.99);
            if relaunch {
                let (_, lift) = world.resource_mut::<RideToggle>().launch_remote(42, 0.0, 240.0).unwrap();
                world.get_mut::<Transform>(root).unwrap().translation.y += lift;
            } else {
                world.get_mut::<Transform>(root).unwrap().translation.x += 1.0;
            }
            world.run_system_cached(restore_step_pose).unwrap();

            // Finish the turn and let the suspension land. Travel alone can mask reversed yaw.
            world.resource_mut::<RideToggle>().parked.get_mut(&root).unwrap().pitch = TAU;
            for _ in 0..120 {
                world.resource_mut::<RideToggle>().drive_remote(root, 0.0, 0.0, 0.0, false);
                tick_riderless(&mut world);
                let ride = world.resource::<RideToggle>();
                assert_eq!(ride.remote_driver(root), Some(42));
                let forward = world.get::<Transform>(root).unwrap().rotation * Vec3::X;
                assert!(forward.dot(start * Vec3::X) > 0.99, "relaunch={relaunch}");
                if !ride.parked[&root].airborne() {
                    break;
                }
            }
            assert!(!world.resource::<RideToggle>().parked[&root].airborne());
        }
    }

    #[test]
    fn wobble_turn_reaches_the_wire_and_leaves_the_bars_straight_after_a_throw() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        let bar = world.spawn((Transform::default(), ChildOf(root))).id();
        world.get_mut::<RideMesh>(root).unwrap().steer = Some(bar);
        let mut ride = world.resource_mut::<RideToggle>();
        let limits = [100.0, 400.0];
        ride.set_wobble(limits);
        ride.parked.insert(root, Suspension::default());
        assert!(ride.reserve_driver(root, 42));
        let r = ride.remote_bikes.get_mut(&root).unwrap();
        r.speed = 900.0;
        r.wobble.hit(500.0, limits, true);
        for i in 0..180 {
            guest_steers(&mut world, root, 0.0, false);
            let ride = world.resource::<RideToggle>();
            let angle = world.get::<Transform>(bar).unwrap().rotation.to_scaled_axis().y;
            if ride.has_thrown_guests() {
                assert_eq!(angle, 0.0);
                assert!(ride.downed.contains_key(&root));
                assert_eq!(world.resource_mut::<RideToggle>().take_thrown_guests().len(), 1);
                return;
            }
            if i == 3 {
                assert!(angle.abs() > 0.05);
            }
            assert!((ride.parts(root).open().steer * BARS_MOST - angle).abs() < 0.003);
        }
        panic!("the unattended wobble should throw the guest");
    }

    #[test]
    fn wobble_turn_of_the_host_bike_is_sent_too() {
        let (mut app, root) = air_test_scene();
        let mut ride = app.world_mut().resource_mut::<RideToggle>();
        let m = ride.mounted.as_mut().unwrap();
        m.wobble.hit(400.0, [100.0, 400.0], true);
        m.wobble.step(0.0, 1.0, 900.0, false, 0.04);
        let shake = m.wobble.bars();
        assert!(shake > 0.04);
        assert!((ride.parts(root).open().steer * BARS_MOST - shake).abs() < 0.003);
    }

    #[test]
    fn a_bike_another_player_drives_leans_into_its_turns_and_settles_when_they_get_off() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        let bar = world.spawn((Transform::default(), ChildOf(root))).id();
        let wheel = world.spawn((Transform::from_xyz(-50.0, 23.0, 0.0), ChildOf(root))).id();
        {
            let mut mesh = world.get_mut::<RideMesh>(root).unwrap();
            mesh.steer = Some(bar);
            mesh.wheel_r = Some(wheel);
        }
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension { stand_lean: STAND_LEAN, ..default() });
        tick_riderless(&mut world);
        let mut last = drawn_left(&world, root);
        assert!((last - STAND_LEAN).abs() < 1e-3, "on its stand: {last}");
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));

        // Straight on, then left and right. No step is more than `most`: the stand's lean is 0.157
        // radians, so coming off it in one step would show. The spring turns the own bike over
        // from upright by about 0.08 a step, and from full lean to full lean by about 0.16.
        let mut run = |steer: f32, most: f32, ticks: usize| {
            for tick in 0..ticks {
                guest_steers(&mut world, root, steer, false);
                let now = drawn_left(&world, root);
                assert!((now - last).abs() < most, "jump at {steer} tick {tick}: {last} to {now}");
                last = now;
            }
            let bars = world.get::<Transform>(bar).unwrap().rotation.to_scaled_axis().y;
            assert!((bars - world.resource::<RideToggle>().bars_turn(root)).abs() < 1e-4);
            (last, bars)
        };
        let (straight, _) = run(0.0, 0.02, 180);
        assert!(straight.abs() < 0.01, "upright on a straight: {straight}");
        let (left, bars) = run(1.0, 0.1, 60);
        assert!(left > 0.2 && bars > 0.02, "left: {left}, bars {bars}");
        let (right, bars) = run(-1.0, 0.18, 60);
        assert!(right < -0.2 && bars < -0.02, "right: {right}, bars {bars}");

        // Its wheels roll forward at its speed, here and in what the others are sent.
        let ride = world.resource::<RideToggle>();
        let sent = ride.parts(root).open();
        assert!((sent.steer * BARS_MOST - bars).abs() < 0.01, "{sent:?}");
        let rolls = ride.remote_forward_speed(root).unwrap() / WHEEL_ROLL;
        assert!(rolls > 1.0 && (sent.wheels[1].speed - rolls).abs() < 0.05, "{sent:?}, {rolls}");
        let before = world.get::<Transform>(wheel).unwrap().rotation;
        guest_steers(&mut world, root, -1.0, false);
        let turned = before.inverse() * world.get::<Transform>(wheel).unwrap().rotation;
        assert!(turned.to_scaled_axis().z < -0.01, "the wheel rolls forward: {turned:?}");
        let bars = world.resource::<RideToggle>().bars_turn(root);

        // Got off in the turn: it stays as it is and goes over onto the stand from there.
        world.resource_mut::<RideToggle>().release_driver(root);
        assert!((world.resource::<RideToggle>().bars_turn(root) - bars).abs() < 1e-4);
        let mut last = drawn_left(&world, root);
        for tick in 0..48 {
            tick_riderless(&mut world);
            let now = drawn_left(&world, root);
            assert!((now - last).abs() < 0.05, "jump off, tick {tick}: {last} to {now}");
            last = now;
        }
        assert!((last - STAND_LEAN).abs() < 1e-3, "on the stand again: {last}");
        assert_eq!(world.resource::<RideToggle>().bars_turn(root), 0.0);
        let at = world.get::<Transform>(wheel).unwrap().translation;
        assert!(at.distance(Vec3::new(-50.0, 23.0, 0.0)) < 1e-3, "the wheel is back in its place: {at}");
        assert!(!world.resource::<RideToggle>().parts(root).turning());
    }

    #[test]
    fn a_bike_another_player_brakes_locks_its_rear_wheel_only() {
        let mut bike = RemoteBike { speed: 464.0, ..default() };
        bike.roll([1.0; 2], false, 0.01);
        assert_eq!(bike.wheel_speed, [464.0; 2]);
        bike.roll([1.0; 2], true, 0.01);
        assert_eq!(bike.wheel_speed, [464.0, 0.0]);
        // Off the ground the front keeps turning as the bike slows.
        bike.speed = 100.0;
        bike.roll([0.0, 1.0], false, 0.01);
        assert_eq!(bike.wheel_speed, [464.0, 100.0]);
    }

    #[test]
    fn the_stand_is_up_while_another_player_rides_or_the_host_says_so() {
        let (mut world, root) = bare_bike_world(&LEDGE_BOXES[..1], Vec3::ZERO);
        world.init_resource::<Time>();
        let leg = world.spawn((Transform::default(), ChildOf(root))).id();
        world.get_mut::<RideMesh>(root).unwrap().stand = Some((leg, Transform::default()));
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        let stand = world.register_system(animate_stand);
        let folded = |world: &mut World| {
            for _ in 0..30 {
                world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(20));
                world.run_system(stand).unwrap();
            }
            world.get::<Transform>(leg).unwrap().rotation.angle_between(Quat::IDENTITY) > 1.0
        };
        assert!(!folded(&mut world), "down while parked");
        // On the host: a guest drives it.
        assert!(world.resource_mut::<RideToggle>().reserve_driver(root, 42));
        assert!(folded(&mut world));
        world.resource_mut::<RideToggle>().release_driver(root);
        assert!(!folded(&mut world), "down again");
        // On a guest: the host says somebody drives it, or that it lies there. How the root is
        // turned here at that moment has no say.
        world.resource_mut::<RideToggle>().set_stand_up_elsewhere([root]);
        assert!(folded(&mut world));
        world.resource_mut::<RideToggle>().set_stand_up_elsewhere([]);
        assert!(!folded(&mut world));
    }

    #[test]
    fn a_bike_another_player_stops_rests_on_a_foot() {
        let mut bike = RemoteBike { speed: 20.0, ..default() };
        let mut stop = |ground: Option<Vec3>| {
            for _ in 0..60 {
                let before = bike.speed;
                bike.speed = (bike.speed - 1.0).max(0.0);
                let foot = ground.filter(|_| comes_to_rest(bike.speed, before));
                bike.finish_lean(foot, 1.0 / 60.0);
            }
            bike.lean
        };
        let lean = stop(Some(Vec3::ZERO));
        assert!((lean - REST_BANK).abs() < 1e-3, "{lean}");
        // Nothing under the foot: it stays upright.
        let lean = stop(None);
        assert!(lean.abs() < 1e-3, "{lean}");
        // In the air it keeps the lean it left the ground with.
        let mut bike = RemoteBike { speed: 900.0, bank: Bank { angle: 0.3, ..default() }, ..default() };
        bike.finish_lean(None, 1.0 / 60.0);
        assert_eq!(bike.lean, 0.3);
    }

    #[test]
    fn a_guest_at_the_bars_puts_the_left_foot_down_when_the_bike_stops() {
        let floor = [(900, [0.0, 0.0, -5.0], [40000.0, 40000.0, 5.0])];
        let (mut world, root) = bare_bike_world(&floor, Vec3::ZERO);
        let mut ride = RideToggle::default();
        ride.set_local_pillion(Some(root), None);
        let mut step = |ride: &mut RideToggle, x: f32, speed: f32| {
            let pose = RidePose { bike_origin: Vec3::X * x, bike_frame: Quat::IDENTITY, ..default() };
            let mut phys = world.resource_mut::<PhysState>();
            ride.rest_on_foot(Some(&mut *phys), root, pose, speed, 1.0 / 60.0).left_ground
        };
        assert_eq!(step(&mut ride, 0.0, 400.0), None, "both feet up while riding");
        let mut last = 0.0;
        for _ in 0..30 {
            let (ground, weight) = step(&mut ride, 0.0, 0.0).expect("a foot goes down");
            assert!(ground.z.abs() < 0.5 && ground.x < -FOOT_OUT, "on the ground at the left: {ground}");
            assert!(weight >= last && weight - last < 0.1, "from {last} to {weight}");
            last = weight;
        }
        assert_eq!(last, 1.0);
        // Off again: the foot goes with the bike and comes up.
        let (ground, weight) = step(&mut ride, 50.0, 200.0).unwrap();
        assert!(weight < 1.0 && ground.x > 0.0, "{ground} {weight}");
        for _ in 0..30 {
            step(&mut ride, 50.0, 400.0);
        }
        assert_eq!(step(&mut ride, 50.0, 400.0), None);
        // The same bike's driver as another screen draws them puts the same foot down as fast.
        let mut own = RideToggle::default();
        own.set_local_pillion(Some(root), None);
        for (x, speed) in [(0.0, 400.0), (0.0, 0.0), (0.0, 0.0), (9.0, 200.0), (30.0, 400.0)] {
            let pose = RidePose { bike_origin: Vec3::X * x, bike_frame: Quat::IDENTITY, ..default() };
            let mut phys = world.resource_mut::<PhysState>();
            let here = own.rest_on_foot(Some(&mut *phys), root, pose, speed, 1.0 / 60.0).left_ground;
            let there = own.rest_driver_on_foot(Some(&mut *phys), root, pose, speed, 1.0 / 60.0).left_ground;
            assert_eq!(here, there, "at {speed}");
        }
        own.keep_driver_feet(&[]);
        assert!(own.driver_feet.is_empty());
        // Getting off forgets it.
        let mut step = |ride: &mut RideToggle, x: f32, speed: f32| {
            let pose = RidePose { bike_origin: Vec3::X * x, bike_frame: Quat::IDENTITY, ..default() };
            let mut phys = world.resource_mut::<PhysState>();
            ride.rest_on_foot(Some(&mut *phys), root, pose, speed, 1.0 / 60.0).left_ground
        };
        step(&mut ride, 50.0, 0.0);
        ride.set_local_pillion(None, None);
        assert!(ride.guest_foot.stop.ground.is_none());
    }

    #[test]
    fn a_driver_of_a_bike_another_game_moves_leans_with_it_as_drawn() {
        let pose = RidePose::default().at_the_bars(bike_rotation(2.0, 0.2, 0.4), 900.0, (1.0, 0.0), 3.0);
        assert!((pose.lean - 0.4).abs() < 1e-4 && (pose.pitch - 0.2).abs() < 1e-4, "{pose:?}");
        // The own bike's rider shifts to the bike's left for a lean to the left.
        assert!((pose.hang_off + 0.4 / BANK_LIMIT).abs() < 1e-4, "{}", pose.hang_off);
    }

    #[test]
    fn parked_bike_hanging_over_a_ledge_falls_over_and_lands_below() {
        // Rear axle on the shelf, middle and front over the drop.
        let start = Vec3::new(30.0, 0.0, 200.0);
        let (mut world, root) = bare_bike_world(&LEDGE_BOXES, start);
        world.resource_mut::<RideToggle>().parked.insert(root, Suspension::default());
        let top = run_until_rest(&mut world, root, 360);
        let end = bike_game_pos(&world, root);
        let ride = world.resource::<RideToggle>();
        assert!(!ride.parked.contains_key(&root), "the stand cannot hold it over the edge");
        assert!(!ride.downed.contains_key(&root), "came to rest within 6 s: at {end:?}");
        assert!(top <= start.z + 5.0, "never rises: top z {top:.1}");
        assert!(end.z.abs() < 20.0, "lies on the floor below: {end:?}");
    }

    #[test]
    fn parked_bike_stands_on_a_gentle_slope_and_falls_and_slides_down_a_steep_one() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        for (deg, falls) in [(15.0_f32, false), (40.0, true)] {
            let (mut world, root) = bare_bike_world(&LEDGE_BOXES[..1], Vec3::ZERO);
            // A ramp rising toward +X from the floor at x = -500.
            let (sn, cs) = deg.to_radians().sin_cos();
            let (x0, hx, hz) = (-500.0, 700.0, 20.0);
            let ramp = CollisionObject {
                node: None,
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Static,
                layer: fnv_phys::layers::STATIC,
                mass: 10.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Box {
                    half_extents: [hx, 300.0, hz],
                }
                .into(),
                shell: 0.0,
                material: None,
                wind: false,
            };
            let report = world.resource_mut::<PhysState>().world.add_ref(
                &fnv_phys::RefPose {
                    form_id: 902,
                    position: [x0 + hx * cs + hz * sn, 0.0, hx * sn - hz * cs],
                    rotation: [cs, 0.0, -sn, 0.0, 1.0, 0.0, sn, 0.0, cs],
                    scale: 1.0,
                },
                &[ramp],
            );
            assert_eq!(report.colliders, 1);
            // Parked along the slope, wheels just above it.
            let start = Vec3::new(0.0, 0.0, -x0 * sn / cs + 2.0);
            let pitch = deg.to_radians();
            *world.get_mut::<Transform>(root).unwrap() =
                Transform::from_translation(space::to_bevy(start.to_array()))
                    .with_rotation(bike_rotation(0.0, pitch, 0.0));
            world.resource_mut::<RideToggle>().parked.insert(
                root,
                Suspension {
                    pitch,
                    grade: pitch,
                    ..default()
                },
            );
            let mut top = f32::MIN;
            for _ in 0..360 {
                tick_riderless(&mut world);
                top = top.max(bike_game_pos(&world, root).z);
            }
            let end = bike_game_pos(&world, root);
            let ride = world.resource::<RideToggle>();
            assert!(top <= start.z + 5.0, "{deg} deg: never rises, top z {top:.1}");
            if falls {
                assert!(!ride.parked.contains_key(&root), "{deg} deg: the stand cannot hold it");
                assert!(end.x < -150.0 && end.z < start.z - 120.0, "{deg} deg: slid down: {end:?}");
            } else {
                assert!(ride.parked.contains_key(&root), "{deg} deg: stays on its stand");
                assert!((end.x - start.x).abs() < 1.0, "{deg} deg: does not creep: {end:?}");
                let ground = (end.x - x0) * sn / cs;
                assert!((end.z - ground).abs() < 10.0, "{deg} deg: on the slope: {end:?}");
            }
        }
    }

    #[test]
    fn held_launch_and_console_lift_survive_the_speed_limiter() {
        for console in [false, true] {
            let mut s = Suspension { wheelbase_m: 1.512, ..default() };
            let mut z = 0.0;
            let mut speed = if console { MAX_SPEED } else { 0.0 };
            if console {
                s.force_wheelie(&mut z, CONSOLE_WHEELIE_DEG.to_radians());
            }
            for tick in 0..192 {
                let dt = 1.0 / 64.0;
                let out = s.step_with_pitch(&mut z, [Some(0.0); 2], PitchInput {
                    speed, gas: 1.0, top_speed: MAX_SPEED, clutch_pop: !console && tick < 16, ..default()
                }, 686.0, dt);
                assert_eq!(out.flip, None, "console={console} tick={tick}");
                speed = next_speed(speed, 1.0, 0.0, false, MAX_SPEED, dt);
                if tick >= 64 {
                    assert!(s.rel_pitch().to_degrees() > 15.0 && s.comp[0] == 0.0);
                }
            }
        }
    }

    #[test]
    fn steady_wheelie_at_balance_angle_holds_with_throttle_feathering() {
        let mut s = Suspension::default();
        let mut z = 0.0;
        let bal = s.wheelie_balance(0.0);
        let target = bal - 2.0_f32.to_radians();
        s.force_wheelie(&mut z, target);
        let mut speed = 250.0;
        let dt = 1.0 / 60.0;
        for _ in 0..180 {
            let err = target - s.pitch;
            let gas = (0.15 + 3.0 * err - 0.5 * s.pitch_rate).clamp(0.0, 1.0);
            let out = s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    gas,
                    speed,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.0,
                dt,
            );
            assert_eq!(out.flip, None);
            assert!(!out.landing_crash);
            speed = next_speed(speed, gas, 0.0, false, MAX_SPEED, dt);
        }
        assert!(s.is_wheelie(), "pitch_deg={}", s.pitch.to_degrees());
        assert!(
            (s.pitch - target).abs() < 5.0_f32.to_radians(),
            "drifted from balance: pitch={:.2} deg vs target={:.2} deg",
            s.pitch.to_degrees(),
            target.to_degrees()
        );
        assert_eq!(s.comp[0], 0.0, "front wheel stays airborne");
        assert!(s.comp[1] > SAG[1], "rear suspension compresses more under full load");
    }

    #[test]
    fn too_much_throttle_flips_past_balance_and_crashes() {
        let dt = 1.0 / 60.0;
        // Starting up in a wheelie and holding full throttle loops past balance + the flip margin.
        let mut s = Suspension::default();
        let mut z = 0.0;
        let bal = s.wheelie_balance(0.0);
        s.force_wheelie(&mut z, CONSOLE_WHEELIE_DEG.to_radians());
        let mut speed = 200.0;
        let mut flipped = None;
        for _ in 0..120 {
            let out = s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    gas: 1.0,
                    speed,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.0,
                dt,
            );
            speed = next_speed(speed, 1.0, 0.0, false, MAX_SPEED, dt);
            if let Some(kind) = out.flip {
                flipped = Some(kind);
                break;
            }
        }
        assert_eq!(flipped, Some(FlipKind::Wheelie));
        assert!(s.pitch > bal + FLIP_MARGIN);
        assert!(s.pitch_rate > 0.0);

        // Flip throw carries pitch rate into ragdoll: loop throws back/up, stoppie throws forward/up.
        let bike_pos = Vec3::ZERO;
        let pivot = Vec3::new(0.0, 0.0, 45.0);
        let loop_w = bike_angular_velocity(0.0, 0.0, 0.0, s.pitch_rate);
        let loop_k = flip_crash_throw(
            bike_pos,
            pivot,
            Vec3::new(200.0, 0.0, 0.0),
            loop_w,
            Vec3::X,
            FlipKind::Wheelie,
        );
        assert!(loop_k.throw_vel.x < 100.0 && loop_k.throw_vel.z > 150.0);
        assert!(loop_k.angvel.y < -s.pitch_rate);

        let endo_w = bike_angular_velocity(0.0, 0.0, 0.0, -4.0);
        let endo_k = flip_crash_throw(
            bike_pos,
            pivot,
            Vec3::new(300.0, 0.0, 0.0),
            endo_w,
            Vec3::X,
            FlipKind::Stoppie,
        );
        assert!(endo_k.throw_vel.x > 500.0 && endo_k.throw_vel.z > 150.0);
        assert!(endo_k.angvel.y > 4.0);
    }

    #[test]
    fn hard_braking_at_600_lifts_the_rear() {
        let dt = 1.0 / 60.0;
        let mut s = Suspension::default();
        let mut z = 0.0;
        let mut speed = 600.0;
        let mut min_pitch_deg = 0.0_f32;
        let mut saw_stoppie = false;
        let mut rear_lifted = false;
        let mut front_compressed = false;
        for _ in 0..30 {
            let out = s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    brake: 1.0,
                    speed,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.0,
                dt,
            );
            assert_eq!(out.flip, None);
            min_pitch_deg = min_pitch_deg.min(s.pitch.to_degrees());
            saw_stoppie |= s.is_stoppie();
            rear_lifted |= s.comp[1] == 0.0;
            front_compressed |= s.comp[0] > SAG[0] + 0.5;
            speed = next_speed(speed, 0.0, 1.0, false, MAX_SPEED, dt);
        }
        assert!(saw_stoppie && min_pitch_deg < -5.0, "min_pitch_deg={min_pitch_deg}");
        assert!(rear_lifted, "rear wheel must leave the ground");
        assert!(front_compressed, "front fork must compress more under stoppie load");

        // Soft braking or braking below 150 u/s must not lift the rear.
        for (init_speed, brake) in [(600.0, 0.4), (120.0, 1.0)] {
            let mut s2 = Suspension::default();
            let mut z2 = 0.0;
            let mut v = init_speed;
            for _ in 0..20 {
                s2.step_with_pitch(
                    &mut z2,
                    [Some(0.0); 2],
                    PitchInput {
                        brake,
                        speed: v,
                        top_speed: MAX_SPEED,
                        ..default()
                    },
                    686.0,
                    dt,
                );
                v = next_speed(v, 0.0, brake, false, MAX_SPEED, dt);
            }
            assert!(!s2.is_stoppie(), "unexpected stoppie for v={init_speed} brake={brake}");
        }
    }

    #[test]
    fn forward_and_back_weight_shift_moves_balance() {
        let s = Suspension::default();
        let wb_back = s.wheelie_balance(-1.0);
        let wb_mid = s.wheelie_balance(0.0);
        let wb_fwd = s.wheelie_balance(1.0);
        assert!(wb_back < wb_mid && wb_mid < wb_fwd);
        let sb_fwd = s.stoppie_balance(1.0);
        let sb_mid = s.stoppie_balance(0.0);
        let sb_back = s.stoppie_balance(-1.0);
        assert!(sb_fwd < sb_mid && sb_mid < sb_back);

        // Leaning back lifts the front under identical full throttle; plain or forward never lifts.
        let dt = 1.0 / 60.0;
        let run_wheelie = |weight_shift| {
            let mut susp = Suspension::default();
            let mut z = 0.0;
            let mut v = 0.0;
            for _ in 0..20 {
                susp.step_with_pitch(
                    &mut z,
                    [Some(0.0); 2],
                    PitchInput {
                        gas: 1.0,
                        weight_shift,
                        speed: v,
                        top_speed: MAX_SPEED,
                        ..default()
                    },
                    686.0,
                    dt,
                );
                v = next_speed(v, 1.0, 0.0, false, MAX_SPEED, dt);
            }
            susp.pitch
        };
        let p_back = run_wheelie(-1.0);
        let p_mid = run_wheelie(0.0);
        let p_fwd = run_wheelie(1.0);
        assert!(
            p_back > p_mid && p_mid >= p_fwd && p_mid.abs() < PITCH_UP_THRESHOLD,
            "p_back={p_back} p_mid={p_mid} p_fwd={p_fwd}"
        );

        // Leaning forward lifts the rear higher under identical hard braking at 600 u/s.
        let run_stoppie = |weight_shift| {
            let mut susp = Suspension::default();
            let mut z = 0.0;
            let mut v = 600.0;
            for _ in 0..18 {
                susp.step_with_pitch(
                    &mut z,
                    [Some(0.0); 2],
                    PitchInput {
                        brake: 1.0,
                        weight_shift,
                        speed: v,
                        top_speed: MAX_SPEED,
                        ..default()
                    },
                    686.0,
                    dt,
                );
                v = next_speed(v, 0.0, 1.0, false, MAX_SPEED, dt);
            }
            -susp.pitch
        };
        assert!(run_stoppie(1.0) > run_stoppie(-1.0));
    }

    #[test]
    fn plain_gas_from_a_roll_never_lifts_but_launch_inputs_do() {
        let dt = 1.0 / 60.0;
        let run = |v0: f32, weight_shift: f32, pop_ticks: usize| {
            let mut s = Suspension::default();
            let mut z = 0.0;
            let mut v = v0;
            let mut peak = 0.0_f32;
            for tick in 0..120 {
                let out = s.step_with_pitch(
                    &mut z,
                    [Some(0.0); 2],
                    PitchInput {
                        gas: 1.0,
                        weight_shift,
                        speed: v,
                        top_speed: MAX_SPEED,
                        clutch_pop: tick < pop_ticks,
                        ..default()
                    },
                    686.0,
                    dt,
                );
                peak = peak.max(s.rel_pitch());
                if out.flip.is_some() {
                    break;
                }
                v = next_speed(v, 1.0, 0.0, false, MAX_SPEED, dt);
            }
            peak
        };
        for v0 in [0.0, 100.0, 200.0, 300.0, 500.0] {
            let plain = run(v0, 0.0, 0);
            assert!(plain < PITCH_UP_THRESHOLD, "plain gas lifted from v={v0}: {plain}");
            let fwd = run(v0, 1.0, 0);
            assert!(fwd < PITCH_UP_THRESHOLD, "forward weight lifted from v={v0}: {fwd}");
        }
        // Weight back also launches from a roll.
        assert!(run(300.0, -1.0, 0) > 15_f32.to_radians());
        assert!(run(0.0, -1.0, 0) > 15_f32.to_radians());
        // A clutch pop lifts with neutral weight.
        assert!(run(100.0, 0.0, 21) > 10_f32.to_radians());
    }

    // Use the same pre-step speed as the ride loop. A raised limiter lets us test
    // acceleration and braking above the default 10 m/s.
    fn ride_pitch_tick(s: &mut Suspension, z: &mut f32, input: &mut PitchInput) {
        let dt = 1.0 / 60.0;
        let out = s.step_with_pitch(z, [Some(0.0); 2], *input, 686.0, dt);
        assert_eq!(out.flip, None, "{input:?}");
        assert!(!out.landing_crash, "{input:?}");
        input.speed = next_speed(input.speed, input.gas, input.brake, false, input.top_speed, dt);
    }

    #[test]
    fn powered_weight_back_lifts_and_holds_until_release_or_forward_shift() {
        for (start, limit, wheelbase_m) in [
            (0.0, 10.0, DEFAULT_WHEELBASE_M),
            (5.0, 10.0, 1.512),
            (10.0, 20.0, DEFAULT_WHEELBASE_M),
            (15.0, 20.0, DEFAULT_WHEELBASE_M),
        ] {
            for release in [true, false] {
                let mut s = Suspension { wheelbase_m, ..default() };
                let mut z = 0.0;
                let mut input = PitchInput {
                    speed: start * UNITS_PER_M,
                    top_speed: limit * UNITS_PER_M,
                    weight_shift: -1.0,
                    gas: 1.0,
                    ..default()
                };
                for tick in 0..180 {
                    ride_pitch_tick(&mut s, &mut z, &mut input);
                    if tick >= 30 {
                        assert!(s.is_wheelie() && s.comp[0] == 0.0, "{input:?} tick={tick}");
                        assert!((15.0..35.0).contains(&s.rel_pitch().to_degrees()));
                    }
                }
                if release {
                    input.gas = 0.0; // Keep holding S.
                } else {
                    input.weight_shift = 1.0; // Keep the throttle open.
                }
                for _ in 0..if release { 72 } else { 24 } {
                    ride_pitch_tick(&mut s, &mut z, &mut input);
                }
                assert_eq!(s.pitch_mode, PitchMode::Grounded, "{input:?}");
            }
        }
    }

    #[test]
    fn held_wheelie_does_not_bounce_on_flat_or_undulating_road() {
        let dt = 1.0 / 60.0;

        // 1. 5 s held wheelie on flat ground: rear suspension must settle smoothly under
        // single-wheel load instead of oscillating at ~2 Hz after lift-off.
        let mut s = Suspension { wheelbase_m: 1.512, ..default() };
        let mut z = 0.0;
        let mut input = PitchInput {
            speed: 200.0,
            top_speed: MAX_SPEED,
            weight_shift: -1.0,
            gas: 1.0,
            ..default()
        };
        let mut peak_comp = 0.0_f32;
        let mut max_rebound_drop = 0.0_f32;
        let mut max_upward_vz = 0.0_f32;
        let mut rear_z_min = f32::INFINITY;
        let mut rear_z_max = f32::NEG_INFINITY;
        for tick in 0..300 {
            ride_pitch_tick(&mut s, &mut z, &mut input);
            peak_comp = peak_comp.max(s.comp[1]);
            if peak_comp > 4.0 {
                max_rebound_drop = max_rebound_drop.max(peak_comp - s.comp[1]);
            }
            if tick >= 12 {
                max_upward_vz = max_upward_vz.max(s.vz);
            }
            if tick >= 30 {
                assert!(s.is_wheelie() && s.comp[0] == 0.0 && s.comp[1] > SAG[1]);
                let rear_z = z - s.half_wheelbase_u() * s.pitch.sin();
                rear_z_min = rear_z_min.min(rear_z);
                rear_z_max = rear_z_max.max(rear_z);
            }
        }
        assert!(
            max_rebound_drop < 0.25 && max_upward_vz < 1.0 && (rear_z_max - rear_z_min) < 0.35,
            "flat wheelie bounced: rebound_drop={max_rebound_drop:.3} max_vz={max_upward_vz:.2} rear_z_pp={:.3}",
            rear_z_max - rear_z_min,
        );

        // 2. 5 s held wheelie over gentle 2-unit (~3 cm) road ripples near the 2 Hz
        // single-wheel natural frequency must not resonate into bump-stop slamming or hopping.
        let mut s = Suspension { wheelbase_m: 1.512, ..default() };
        let mut z = 0.0;
        let mut speed = 600.0;
        let mut x = 0.0_f32;
        let mut min_comp = f32::INFINITY;
        let mut max_comp = 0.0_f32;
        let mut max_vz_abs = 0.0_f32;
        for tick in 0..300 {
            x += speed * dt;
            let dx = s.half_wheelbase_u() * s.pitch.cos();
            let road_h = |px: f32| 2.0 * (std::f32::consts::TAU * px / 300.0).sin();
            let road = [Some(road_h(x + dx)), Some(road_h(x - dx))];
            let out = s.step_with_pitch(
                &mut z,
                road,
                PitchInput {
                    speed,
                    top_speed: MAX_SPEED,
                    weight_shift: -1.0,
                    gas: 1.0,
                    ..default()
                },
                686.0,
                dt,
            );
            assert_eq!(out.flip, None);
            assert!(!out.landing_crash);
            speed = next_speed(speed, 1.0, 0.0, false, MAX_SPEED, dt);
            if tick >= 30 {
                assert!(s.is_wheelie() && s.comp[0] == 0.0);
                min_comp = min_comp.min(s.comp[1]);
                max_comp = max_comp.max(s.comp[1]);
                max_vz_abs = max_vz_abs.max(s.vz.abs());
            }
        }
        assert!(
            min_comp > 2.0 && max_comp < TRAVEL[1] - 0.3 && max_vz_abs < 22.0,
            "rippled road wheelie resonated: comp=[{min_comp:.3}, {max_comp:.3}] max_vz={max_vz_abs:.2}",
        );

        // 3. Steady +10 deg uphill wheelie at top speed must not crush rear travel into the
        // bump stop from damping world vz instead of road-relative velocity.
        let mut s = Suspension { wheelbase_m: 1.512, ..default() };
        let mut z = 0.0;
        let mut speed = 600.0;
        let mut x = 0.0_f32;
        let slope = 10.0_f32.to_radians().tan();
        let mut max_uphill_comp = 0.0_f32;
        for tick in 0..240 {
            x += speed * dt;
            let dx = s.half_wheelbase_u() * s.pitch.cos();
            let road_h = |px: f32| (px - 400.0).max(0.0) * slope;
            let road = [Some(road_h(x + dx)), Some(road_h(x - dx))];
            let out = s.step_with_pitch(
                &mut z,
                road,
                PitchInput {
                    speed,
                    top_speed: MAX_SPEED,
                    weight_shift: -1.0,
                    gas: 1.0,
                    ..default()
                },
                686.0,
                dt,
            );
            assert_eq!(out.flip, None);
            assert!(!out.landing_crash);
            speed = next_speed(speed, 1.0, 0.0, false, MAX_SPEED, dt);
            if tick >= 90 {
                assert!(s.is_wheelie() && s.comp[0] == 0.0);
                max_uphill_comp = max_uphill_comp.max(s.comp[1]);
            }
        }
        assert!(
            max_uphill_comp < 5.5,
            "uphill wheelie crushed rear suspension: max_comp={max_uphill_comp:.3}",
        );
    }

    #[test]
    fn leaning_into_a_loaded_lift_recovers_a_falling_wheel() {
        for rear_up in [false, true] {
            let sign = if rear_up { -1.0 } else { 1.0 };
            let mut s = Suspension {
                pitch_mode: if rear_up { PitchMode::Stoppie } else { PitchMode::Wheelie },
                pitch: sign * 14_f32.to_radians(),
                pitch_rate: -sign * 0.8,
                ..default()
            };
            let mut z = s.half_wheelbase_u() * s.pitch.sin().abs();
            let mut input = PitchInput {
                speed: 15.0 * UNITS_PER_M,
                top_speed: 20.0 * UNITS_PER_M,
                gas: if rear_up { 0.0 } else { 1.0 },
                brake: if rear_up { 1.0 } else { 0.0 },
                weight_shift: -sign,
                ..default()
            };
            for _ in 0..20 {
                ride_pitch_tick(&mut s, &mut z, &mut input);
                assert!(s.rel_pitch() * sign > PITCH_UP_THRESHOLD);
            }
            assert!(s.rel_pitch().to_degrees() * sign > 17.0, "{input:?}");
        }
    }

    #[test]
    fn no_launch_at_the_limiter_or_with_a_stale_clutch_pop() {
        for gas in [0.0, 1.0] {
            let mut s = Suspension::default();
            let mut z = 0.0;
            let mut input = PitchInput {
                speed: MAX_SPEED,
                top_speed: MAX_SPEED,
                gas,
                weight_shift: -1.0,
                clutch_pop: true,
                ..default()
            };
            for _ in 0..30 {
                ride_pitch_tick(&mut s, &mut z, &mut input);
                assert_eq!(s.pitch_mode, PitchMode::Grounded);
            }
        }
    }

    #[test]
    fn weight_alone_or_forward_under_power_keeps_both_wheels_down() {
        for start in [0.0, 5.0, 10.0, 15.0] {
            for (gas, weight_shift) in [(0.0, -1.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
                let mut s = Suspension::default();
                let mut z = 0.0;
                let mut input = PitchInput {
                    speed: start * UNITS_PER_M,
                    top_speed: 20.0 * UNITS_PER_M,
                    gas,
                    weight_shift,
                    ..default()
                };
                for _ in 0..90 {
                    ride_pitch_tick(&mut s, &mut z, &mut input);
                    assert_eq!(s.pitch_mode, PitchMode::Grounded, "{input:?}");
                    assert!(s.rel_pitch().abs() < PITCH_UP_THRESHOLD);
                }
            }
        }
    }

    #[test]
    fn hard_braking_forward_lifts_rear_and_weight_back_prevents_or_recovers_it() {
        for weight_shift in [-1.0, 1.0] {
            let mut s = Suspension::default();
            let mut z = 0.0;
            let mut input = PitchInput {
                speed: 15.0 * UNITS_PER_M,
                top_speed: 20.0 * UNITS_PER_M,
                brake: 1.0,
                weight_shift,
                ..default()
            };
            for _ in 0..18 {
                let before = input.speed;
                ride_pitch_tick(&mut s, &mut z, &mut input);
                assert!(input.speed < before);
                if weight_shift < 0.0 {
                    assert_eq!(s.pitch_mode, PitchMode::Grounded);
                }
            }
            if weight_shift > 0.0 {
                assert!(s.is_stoppie() && s.comp[1] == 0.0);
                assert!(s.rel_pitch().to_degrees() < -10.0);
            }
            input.weight_shift = -1.0;
            for _ in 0..22 {
                ride_pitch_tick(&mut s, &mut z, &mut input);
            }
            assert_eq!(s.pitch_mode, PitchMode::Grounded);
            assert!(input.speed > 0.0);
        }
    }

    #[test]
    fn weight_shift_holds_or_kills_a_wheelie() {
        let dt = 1.0 / 60.0;
        let run = |weight_shift: f32, ticks: usize| {
            let mut s = Suspension::default();
            let mut z = 0.0;
            s.force_wheelie(&mut z, 30_f32.to_radians());
            let mut flip = None;
            for _ in 0..ticks {
                let out = s.step_with_pitch(
                    &mut z,
                    [Some(0.0); 2],
                    PitchInput {
                        gas: 0.3,
                        weight_shift,
                        speed: 250.0,
                        top_speed: MAX_SPEED,
                        ..default()
                    },
                    686.0,
                    dt,
                );
                assert!(!out.landing_crash, "weight_shift={weight_shift}");
                flip = flip.or(out.flip);
                if s.pitch_mode == PitchMode::Grounded {
                    break;
                }
            }
            (s, flip)
        };
        let (back, _) = run(-1.0, 20);
        let (mid, _) = run(0.0, 20);
        let (fwd, _) = run(1.0, 20);
        let [b, m, f] = [back.pitch, mid.pitch, fwd.pitch].map(f32::to_degrees);
        assert!(b - m > 8.0, "S must raise strongly: back={b} mid={m}");
        assert!(m - f > 3.0, "W must drop: mid={m} fwd={f}");
        let (fwd_long, flip) = run(1.0, 120);
        assert_eq!(flip, None);
        assert_eq!(fwd_long.pitch_mode, PitchMode::Grounded, "W puts the front down");
    }

    #[test]
    fn flip_waits_for_balance_plus_20_and_brake_or_w_recovers() {
        let dt = 1.0 / 60.0;
        let bal = Suspension::default().wheelie_balance(0.0);
        // Past balance but inside the recovery window.
        let start = bal + 12_f32.to_radians();
        let run = |brake: f32, weight_shift: f32| {
            let mut s = Suspension::default();
            let mut z = 0.0;
            s.force_wheelie(&mut z, start);
            let mut v = 250.0;
            for _ in 0..120 {
                let out = s.step_with_pitch(
                    &mut z,
                    [Some(0.0); 2],
                    PitchInput {
                        brake,
                        weight_shift,
                        speed: v,
                        top_speed: MAX_SPEED,
                        ..default()
                    },
                    686.0,
                    dt,
                );
                if out.flip.is_some() || out.landing_crash {
                    return (s, out.flip, out.landing_crash);
                }
                v = next_speed(v, 0.0, brake, false, MAX_SPEED, dt);
            }
            (s, None, false)
        };
        let (s, flip, _) = run(0.0, 0.0);
        assert_eq!(flip, Some(FlipKind::Wheelie), "no input past balance still goes over");
        assert!(s.pitch > bal + 19.9_f32.to_radians(), "flipped early at {}", s.pitch.to_degrees());
        for (brake, ws) in [(1.0, 0.0), (0.0, 1.0), (0.5, 1.0)] {
            let (s, flip, crash) = run(brake, ws);
            assert_eq!(flip, None, "brake={brake} ws={ws}");
            assert!(!crash, "brake={brake} ws={ws}");
            assert_eq!(s.pitch_mode, PitchMode::Grounded, "brake={brake} ws={ws}");
        }
    }

    #[test]
    fn rider_pose_inputs_ease_without_snapping_or_overshoot() {
        let dt = 1.0 / 60.0;
        let mut e = Ease::default();
        let first = e.step(1.0, POSE_EASE_TIME, dt);
        assert!(first > 0.0 && first < 0.2, "first={first}");
        let (mut prev, mut t, mut reached) = (first, dt, None);
        while t < 1.0 {
            let x = e.step(1.0, POSE_EASE_TIME, dt);
            assert!(x >= prev - 1e-6 && x <= 1.0 + 1e-4, "x={x} t={t}");
            t += dt;
            if reached.is_none() && x >= 0.9 {
                reached = Some(t);
            }
            prev = x;
        }
        let reached = reached.expect("eased to target");
        assert!((0.2..=0.4).contains(&reached), "reached={reached}");
        assert!((e.x - 1.0).abs() < 1e-3);
        // Zero dt holds the value.
        assert_eq!(e.step(0.0, POSE_EASE_TIME, 0.0), e.x);

        let mut p = PoseEase::default();
        p.step(1.0, 1.0, -1.0, 1.0, POSE_EASE_TIME, dt);
        for ch in [p.throttle.x, p.brake.x, -p.weight_shift.x, p.hang_off.x] {
            assert!(ch > 0.0 && ch < 0.2, "snapped: {ch}");
        }
        for _ in 0..60 {
            p.step(0.0, 0.0, 0.0, 0.0, POSE_EASE_TIME, dt);
        }
        assert!(p.weight_shift.x.abs() < 0.01 && p.throttle.x.abs() < 0.01);
    }

    #[test]
    fn chase_camera_motion_is_subtle() {
        let mut motion = CameraMotion::default();
        let mut peak = 0.0_f32;
        for _ in 0..120 {
            peak = peak.max(motion.pitch(1.0, 1.0 / 120.0).abs());
        }
        assert!(peak <= 0.02_f32.to_radians(), "shake={}", peak.to_degrees());
        motion.land(-2.0 * LAND_SPEED);
        for _ in 0..60 {
            peak = peak.max(motion.pitch(0.0, 1.0 / 120.0).abs());
        }
        assert!(peak <= 0.7_f32.to_radians(), "kick={}", peak.to_degrees());
    }

    /// A mod's `SetRideHandling 0.42 0.8 1070 80 55 0.7 60`.
    fn handling() -> RideHandling {
        RideHandling::from_script([0.42, 0.8, 1070.0, 80.0, 55.0, 0.7, 60.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    }

    #[test]
    fn the_lean_a_mod_asks_for_stops_at_55_degrees() {
        let mut asked = [0.42, 3.0, 1080.0, 80.0, 55.0, 0.7, 60.0, 0.8, 0.3, 2.6, 80.0, 1.0];
        assert_eq!(RideHandling::from_script(asked).lean_limit(), BANK_LIMIT_MOST);
        asked[10] = 25.0;
        assert_eq!(RideHandling::from_script(asked).lean_limit(), 25_f32.to_radians(), "less than stock is allowed");
    }

    #[test]
    fn a_mod_may_ask_for_more_lean_and_handbrake_swing() {
        let mut asked = [0.42, 1.55, 1080.0, 80.0, 55.0, 0.7, 60.0, 0.8, 0.3, 2.6, 0.0, 0.0];
        let unasked = RideHandling::from_script(asked);
        assert_eq!((unasked.lean_limit(), unasked.swing_share()), (BANK_LIMIT, 1.0), "unasked, as the engine has it");
        asked[10..].copy_from_slice(&[55.0, 1.35]);
        let more = RideHandling::from_script(asked);
        assert_eq!((more.lean_limit(), more.swing_share()), (55_f32.to_radians(), 1.35));
        // A full steer at speed leans the bike to what it asks for, or to the limit.
        for (handling, lean) in [(unasked, 40.0_f32), (more, 52.8)] {
            let mut bank = Bank { handling, ..default() };
            let (gravity, v, dt) = (686.0, 1944.0, 1.0 / 60.0);
            let rate = handling.turn_rate(2.0, v, gravity) * 0.85;
            for _ in 0..240 {
                bank.steer_with_limit(rate, v, gravity, handling.lean_limit(), dt, dt);
            }
            assert!((bank.angle.to_degrees() - lean).abs() < 0.3, "leaned {} for {lean}", bank.angle.to_degrees());
        }
    }

    fn pedals(steer: f32) -> RideControls {
        RideControls { gas: 1.0, brake: 1.0, steer, ..default() }
    }

    #[test]
    fn a_burnout_swings_the_rear_about_a_front_wheel_that_stays() {
        for fps in [30.0_f32, 144.0] {
            let (mut burn, mut pos, mut yaw, mut speed) = (Burnout::default(), Vec3::ZERO, 0.0_f32, 0.0_f32);
            assert!(burn.held(2.5, &mut pedals(1.0), speed, true));
            let front = Vec3::X * 45.0;
            for _ in 0..(2.0 * fps) as u32 {
                burn.step(2.5, 1.0, (&mut pos, &mut yaw, &mut speed), 45.0, 1.0 / fps);
                let now = pos + Vec3::new(yaw.cos(), yaw.sin(), 0.0) * 45.0;
                assert!(now.distance(front) < 0.5, "the front wheel went {} units at {fps} fps", now.distance(front));
            }
            // Two seconds at 2.5 rad/s, less what getting up to it costs.
            assert!((yaw - 4.6).abs() < 0.1, "turned {yaw} at {fps} fps");
        }
    }

    #[test]
    fn a_burnout_needs_both_pedals_and_little_speed() {
        let mut burn = Burnout::default();
        assert!(!burn.held(0.0, &mut pedals(0.0), 0.0, true), "no rate, no burnout");
        let mut fast = pedals(0.0);
        assert!(!burn.held(2.5, &mut fast, 2.0 * BURN_BELOW, true));
        assert_eq!((fast.gas, fast.brake), (0.0, 1.0), "at speed the brake alone works");
        assert!(!burn.held(2.5, &mut pedals(0.0), 0.0, false), "not in the air");
        assert!(burn.held(2.5, &mut pedals(0.0), 0.5 * BURN_BELOW, true));
        let mut gas = RideControls { gas: 1.0, ..default() };
        assert!(!burn.held(2.5, &mut gas, 0.0, true), "letting the brake go ends it");
        assert_eq!(gas.gas, 1.0);
    }

    /// Yaw the handbrake adds in `seconds` of full left steering, at `fps`, and the slide it ends in.
    fn slid(seconds: f32, fps: f32, speed: f32) -> (f32, Slide) {
        let handling = RideHandling { slide: 0.8, regrip: 0.3, ..handling() };
        let (mut slide, mut yaw) = (Slide::default(), 0.0);
        for _ in 0..(seconds * fps).round() as u32 {
            yaw += slide.step(true, 1.0, speed, handling, 1.0 / fps).1 / fps;
        }
        (yaw, slide)
    }

    #[test]
    fn a_handbrake_slide_builds_up_and_is_caught_over_time() {
        assert!(slid(0.1, 60.0, 300.0).0 < 0.002, "a tap turns the bike a little");
        assert!(slid(0.7, 60.0, 300.0).1.swing < 1.0);
        assert_eq!(slid(0.85, 60.0, 300.0).1, Slide { lock: 1.0, swing: 1.0 });
        assert_eq!(slid(0.65, 60.0, 1200.0).1.swing, 1.0, "quicker when fast");
        assert!((slid(1.0, 30.0, 300.0).0 - slid(1.0, 144.0, 300.0).0).abs() < 0.01);

        let handling = RideHandling { slide: 0.8, regrip: 0.3, ..handling() };
        let mut slide = Slide { lock: 1.0, swing: 1.0 };
        let mut last = 1.0;
        for _ in 0..18 {
            let (_, swing) = slide.step(false, 1.0, 300.0, handling, 1.0 / 60.0);
            assert!(swing <= last && last - swing < 0.1, "no snap: {last} to {swing}");
            last = swing;
        }
        slide.step(false, 1.0, 300.0, handling, 1.0 / 60.0);
        assert_eq!(slide, Slide::default());

        let mut straight = Slide::default();
        assert_eq!(straight.step(true, 0.0, 300.0, handling, 0.1).1, 0.0, "no steering, no turn");
        let mut across = Slide { lock: 1.0, swing: 1.0 };
        across.step(true, -1.0, 300.0, handling, 0.15);
        assert!(across.swing > 0.0, "the other way goes back through straight first");
    }

    /// Ticks a handled bike on flat road, returning whether the rider was thrown.
    fn handled_ride(s: &mut Suspension, z: &mut f32, input: PitchInput, ticks: usize) -> bool {
        let mut thrown = false;
        for _ in 0..ticks {
            let out = s.step_with_pitch(z, [Some(0.0); 2], input, 686.0, 1.0 / 60.0);
            thrown |= out.flip.is_some();
        }
        thrown
    }

    #[test]
    fn a_stick_pulled_back_while_steering_lifts_no_wheel() {
        let mut s = Suspension { comp: SAG, handling: handling(), ..default() };
        let mut z = 0.0;
        let input = PitchInput {
            gas: 1.0,
            weight_shift: -1.0,
            speed: 200.0,
            top_speed: MAX_SPEED,
            lean: 20_f32.to_radians(),
            ..default()
        };
        handled_ride(&mut s, &mut z, input, 90);
        assert!(!s.is_wheelie(), "{}", s.rel_pitch());
        handled_ride(&mut s, &mut z, PitchInput { lean: 0.0, ..input }, 60);
        assert!(s.is_wheelie(), "upright, the same pull lifts");
    }

    #[test]
    fn at_speed_the_front_comes_up_only_for_a_hard_and_long_pull() {
        let mut s = Suspension { comp: SAG, handling: handling(), ..default() };
        let mut z = 0.0;
        let input = PitchInput {
            gas: 1.0,
            weight_shift: -0.8,
            speed: 1500.0,
            top_speed: 1960.0,
            ..default()
        };
        handled_ride(&mut s, &mut z, input, 120);
        assert!(!s.is_wheelie(), "a part pull lifted it: {}", s.rel_pitch());
        let hard = PitchInput { weight_shift: -1.0, ..input };
        handled_ride(&mut s, &mut z, hard, 30);
        assert!(!s.is_wheelie(), "half a second was enough: {}", s.rel_pitch());
        handled_ride(&mut s, &mut z, hard, 60);
        assert!(s.is_wheelie(), "{}", s.rel_pitch());
    }

    /// The bike at `speed` u/s and `fps` over a flat road breaking down into a 20 degree descent:
    /// how often it left the road.
    fn left_the_road(rough: f32, speed: f32, fps: f32) -> u32 {
        let mut s = Suspension { wheelbase_m: 1.512, comp: SAG, ..default() };
        s.feel.rough_absorption = rough;
        let (mut x, mut z, dt) = (-200.0_f32, 0.0_f32, 1.0 / fps);
        let road_h = |px: f32| -px.max(0.0) * 20_f32.to_radians().tan();
        let (mut left, mut down) = (0, true);
        while x < 1500.0 {
            x += speed * s.grade.cos() * dt;
            let dx = s.half_wheelbase_u() * s.pitch.cos();
            let road = [Some(road_h(x + dx)), Some(road_h(x - dx))];
            let input = PitchInput { speed, top_speed: 1960.0, ..default() };
            s.step_with_pitch(&mut z, road, input, 686.0, dt);
            if down && s.airborne() {
                left += 1;
            }
            down = !s.airborne();
        }
        left
    }

    #[test]
    fn a_road_breaking_downhill_keeps_the_wheels_of_a_bike_that_soaks_up_rough_ground() {
        for fps in [30.0_f32, 60.0, 144.0] {
            assert_eq!(left_the_road(0.7, 1244.0, fps), 0, "at {fps} fps");
            assert!(left_the_road(0.0, 1244.0, fps) > 0, "unasked, as before, at {fps} fps");
        }
    }

    /// A bike at `speed` u/s and `fps` on a flat road that breaks down into a `deg` descent,
    /// ridden to `end`: how far its nose rose above the road past the break, and whether it was
    /// left in a wheelie.
    fn down_the_break(speed: f32, deg: f32, fps: f32, end: f32, input: PitchInput) -> (f32, bool) {
        let mut s = Suspension { wheelbase_m: 1.512, comp: SAG, handling: handling(), ..default() };
        s.feel.rough_absorption = 0.7;
        let (mut x, mut z, dt) = (-200.0_f32, 0.0_f32, 1.0 / fps);
        let road_h = |px: f32| -px.max(0.0) * deg.to_radians().tan();
        let mut worst = 0.0_f32;
        while x < end {
            x += speed * dt;
            let dx = s.half_wheelbase_u() * s.pitch.cos();
            let road = [Some(road_h(x + dx)), Some(road_h(x - dx))];
            s.step_with_pitch(&mut z, road, PitchInput { speed, top_speed: 1960.0, ..input }, 686.0, dt);
            // Half a second past the break the nose has had time to settle.
            if x > 0.5 * speed {
                worst = worst.max(s.pitch.to_degrees() + deg);
            }
        }
        (worst, s.is_wheelie())
    }

    #[test]
    fn the_nose_follows_a_falling_road_under_a_bike_that_soaks_up_rough_ground() {
        // 80 km/h is 1556 u/s; full gas must not hold the front wheel up.
        for fps in [60.0_f32, 144.0, 240.0] {
            for gas in [0.0_f32, 1.0] {
                for deg in [20.0_f32, 27.0] {
                    let input = PitchInput { gas, ..default() };
                    let (worst, wheelie) = down_the_break(1556.0, deg, fps, 2500.0, input);
                    assert!(worst < 4.0 && !wheelie, "nose {worst} up: {deg} deg, {fps} fps, gas {gas}");
                }
            }
        }
    }

    #[test]
    fn a_wheelie_asked_for_on_a_falling_road_still_lifts_the_front_wheel() {
        for fps in [60.0_f32, 144.0] {
            let input = PitchInput { gas: 1.0, weight_shift: -1.0, ..default() };
            let (worst, wheelie) = down_the_break(600.0, 20.0, fps, 1000.0, input);
            assert!(wheelie && worst > 10.0, "nose {worst}, wheelie {wheelie} at {fps} fps");
        }
    }

    #[test]
    fn a_drop_in_the_road_still_throws_a_bike_that_soaks_up_rough_ground() {
        let mut s = Suspension { wheelbase_m: 1.512, comp: SAG, handling: handling(), ..default() };
        s.feel.rough_absorption = 0.7;
        let mut z = 0.0;
        let input = PitchInput { speed: 1556.0, top_speed: 1960.0, ..default() };
        s.step_with_pitch(&mut z, [Some(0.0); 2], input, 686.0, 1.0 / 60.0);
        s.step_with_pitch(&mut z, [Some(-200.0); 2], input, 686.0, 1.0 / 60.0);
        assert!(s.airborne(), "a ledge is left, not followed");
        assert!(z > -20.0, "not set down on the road below: {z}");
    }

    #[test]
    fn under_handling_a_wheelie_is_asked_for_held_and_rises_slowly() {
        let mut s = Suspension { comp: SAG, handling: handling(), ..default() };
        let mut z = 0.0;
        let input = |gas, weight_shift, clutch_pop| PitchInput {
            gas,
            weight_shift,
            clutch_pop,
            speed: 200.0,
            top_speed: MAX_SPEED,
            ..default()
        };
        // A brake let go and the throttle opened, stick at rest: both wheels stay down.
        handled_ride(&mut s, &mut z, input(1.0, 0.0, true), 90);
        assert!(!s.is_wheelie());
        handled_ride(&mut s, &mut z, input(1.0, -1.0, false), 12);
        assert!(!s.is_wheelie(), "not held long enough");
        handled_ride(&mut s, &mut z, input(1.0, -1.0, false), 50);
        let up = s.rel_pitch().to_degrees();
        assert!(s.is_wheelie() && (10.0..50.0).contains(&up), "{up}");
        assert!(s.pitch_rate <= 56_f32.to_radians(), "{}", s.pitch_rate);
        // Part way back holds it.
        assert!(!handled_ride(&mut s, &mut z, input(1.0, -0.5, false), 120));
        let held = s.rel_pitch().to_degrees();
        assert!(s.is_wheelie() && (5.0..55.0).contains(&held), "{held}");
        // Held right back far too long, the rider goes off the back.
        assert!(handled_ride(&mut s, &mut z, input(1.0, -1.0, false), 240));
    }

    #[test]
    fn under_handling_the_brake_alone_never_tips_the_bike_over() {
        for (stick, least, most) in [(0.0_f32, 25.0, 52.0), (1.0, 40.0, 72.0)] {
            let mut s = Suspension { comp: SAG, handling: handling(), ..default() };
            let (mut z, mut deepest) = (0.0, 0.0_f32);
            for _ in 0..120 {
                let input = PitchInput {
                    brake: 1.0,
                    weight_shift: stick,
                    speed: 1900.0,
                    top_speed: DEFAULT_TOP_SPEED,
                    ..default()
                };
                assert!(!handled_ride(&mut s, &mut z, input, 1));
                deepest = deepest.max(-s.rel_pitch().to_degrees());
            }
            assert!((least..most).contains(&deepest), "stick {stick}: {deepest}");
        }
    }

    #[test]
    fn under_handling_the_air_keeps_its_spin_and_still_turns_a_flip() {
        let airborne = |pitch_rate| Suspension { pitch_rate, handling: handling(), ..default() };
        let step = |s: &mut Suspension, gas, weight_shift, ticks| {
            let mut z = 500.0;
            for _ in 0..ticks {
                let input = PitchInput { gas, weight_shift, top_speed: MAX_SPEED, ..default() };
                let _ = s.step_with_pitch(&mut z, [None; 2], input, 686.0, 1.0 / 60.0);
            }
        };
        let mut s = airborne(0.0);
        step(&mut s, 1.0, 0.0, 60);
        assert_eq!(s.pitch, 0.0, "the throttle alone turns nothing");
        let mut s = airborne(1.0);
        step(&mut s, 0.0, 0.0, 30);
        assert!(s.pitch_rate > 0.6, "{}", s.pitch_rate);
        let mut s = airborne(0.0);
        step(&mut s, 0.0, -1.0, 108);
        assert!(s.pitch >= std::f32::consts::TAU, "{}", s.pitch.to_degrees());
        assert!(s.pitch_rate <= 253_f32.to_radians());
    }

    #[test]
    fn an_air_share_above_one_only_makes_the_flip_faster() {
        let asked = |air| RideHandling { air, ..handling() };
        // The stick held for so many steps from no spin: how far over, and how fast by then.
        let held = |air, ticks| {
            let mut s = Suspension { handling: asked(air), ..default() };
            let mut z = 500.0;
            for _ in 0..ticks {
                let input = PitchInput { weight_shift: -1.0, top_speed: MAX_SPEED, ..default() };
                let _ = s.step_with_pitch(&mut z, [None; 2], input, 686.0, 1.0 / 60.0);
            }
            (s.pitch, s.pitch_rate)
        };
        let turn = std::f32::consts::TAU;
        assert!(held(1.0, 72).0 < turn, "1.2 s is not enough at the engine's own");
        assert!(held(1.4, 64).0 >= turn, "{}", held(1.4, 64).0.to_degrees());
        assert!(held(1.5, 60).0 >= turn, "{}", held(1.5, 60).0.to_degrees());
        assert!((held(1.5, 120).1 - 540_f32.to_radians()).abs() < 1e-3);

        // Sideways a full stick is as fast as at 1.
        let sideways = |air: f32| {
            let (mut yaw, mut rate, mut bank) = (0.0, 0.0, Bank::default());
            for _ in 0..90 {
                step_air_angles(&mut yaw, &mut rate, &mut bank, air, 1.0 / 60.0);
            }
            (yaw, bank.angle)
        };
        assert_eq!(sideways(1.5), sideways(1.0));

        // A landing keeps no more of the faster spin than of the engine's own.
        let landed = |rate: f32| Suspension { pitch_rate: rate.to_radians(), ..default() }.landed_spin(1.0).to_degrees();
        assert!((landed(252.0) - 63.0).abs() < 1e-3);
        assert!((landed(360.0) - 90.0).abs() < 1e-3);
        assert!((landed(-540.0) + 90.0).abs() < 1e-3);
    }

    #[test]
    fn under_handling_a_landing_holds_up_to_its_angle() {
        let landing = |degrees: f32| AirLanding {
            clean: false,
            wheels_first: true,
            nose_up: false,
            pitch_err: degrees.to_radians(),
            lean_err: 0.0,
            yaw_err: 0.0,
        };
        let (land, up) = (handling().land, handling().fall);
        assert!(!handled_landing(&landing(50.0), land, up));
        assert!(handled_landing(&landing(79.0), land, up));
        // The rear wheel first, front high: a wheelie set down.
        let rear = |degrees: f32| AirLanding { nose_up: true, ..landing(degrees) };
        assert!(!handled_landing(&rear(79.0), land, up));
        assert!(handled_landing(&rear(87.0), land, up));
    }

    /// The car mod's own limit of 1550: a fall of 2655 threw nobody once flips were on.
    #[test]
    fn under_handling_a_fall_above_the_limit_throws_the_rider_of_any_bike() {
        let limits = Some(CrashTolerance { max_land_fall_speed: 1550.0, ..example_limits() });
        let level = || evaluate_air_landing(0.0, 0.0, 0.0, None, 1600.0, Vec3::Z);
        let friend = Suspension { handling: handling(), comp: [1.0; 2], ..default() };
        for (fall, thrown) in [(695.0, false), (980.0, false), (1550.0, false), (1551.0, true), (2655.0, true)] {
            assert_eq!(landing_crash(&level(), fall, &handling(), limits), thrown, "own, {fall}");
            let step = GuestStep { outcome: default(), landed: Some((level(), fall)), struck: (0.0, 0.0, None), speed: 900.0 };
            let crash = guest_crash(&friend, 0.0, limits, &step);
            assert_eq!(crash.is_some(), thrown, "a friend's, {fall}");
            assert!(crash.is_none_or(|(kind, lost)| matches!(kind, CrashKind::Impact) && lost >= fall));
        }
        assert!(!landing_crash(&level(), 2655.0, &handling(), None), "no limit asked for");
    }

    #[test]
    fn a_guest_cannot_read_the_previous_landing_after_an_airborne_exit_or_remount() {
        let root = Entity::PLACEHOLDER;
        let mut ride = RideToggle::default();
        ride.set_local_pillion(Some(root), None);
        ride.guest_airborne = true;
        ride.feel_fall(root, 500.0, 0.1);
        ride.feel_fall(root, 300.0, 0.1);
        ride.guest_airborne = false;
        ride.feel_fall(root, 300.0, 0.1);
        ride.set_local_pillion(None, None);
        assert_eq!(ride.landing_speed(), 2000.0, "a confirmed landing survives ejection");
        ride.set_local_pillion(Some(root), None);
        assert_eq!(ride.landing_speed(), 0.0, "new ride");
        ride.landing_fall = 2000.0;
        ride.guest_airborne = true;
        ride.feel_fall(root, 500.0, 0.1);
        ride.feel_fall(root, 450.0, 0.1);
        ride.set_local_pillion(None, None);
        assert_eq!(ride.landing_speed(), 0.0, "no confirmed touchdown on this flight");
    }

    /// A guest is told no falling speed: its own game takes it from the bike it draws.
    #[test]
    fn a_guest_knows_how_fast_its_bike_came_down() {
        let root = Entity::PLACEHOLDER;
        let mut ride = RideToggle { local_pillion: Some(root), guest_airborne: true, ..default() };
        let (dt, mut z, mut fall) = (1.0 / 60.0, 5000.0, 0.0);
        ride.feel_fall(root, z, dt);
        while fall < 1600.0 {
            fall += 686.0 * dt;
            z -= fall * dt;
            ride.feel_fall(root, z, dt);
        }
        assert_eq!(ride.landing_speed(), 0.0, "still in the air");
        // The host's word that it is down comes a little after the bike is drawn there.
        ride.feel_fall(root, z, dt);
        ride.guest_airborne = false;
        ride.feel_fall(root, z, dt);
        let told = ride.landing_speed();
        assert!((1500.0..=1620.0).contains(&told), "{told}");
        ride.feel_fall(root, z, dt);
        assert_eq!(ride.landing_speed(), told, "until it is in the air again");
        ride.guest_airborne = true;
        ride.feel_fall(root, z + 40000.0, dt);
        ride.guest_airborne = false;
        ride.feel_fall(root, z + 40000.0, dt);
        assert_eq!(ride.landing_speed(), told, "put elsewhere is no fall");
    }

    #[test]
    fn a_wheelie_stick_still_held_does_not_spin_the_bike_in_the_air() {
        let airborne = |pitch_rate| Suspension { pitch_rate, handling: handling(), ..default() };
        let step = |s: &mut Suspension, gas, weight_shift, ticks| {
            let mut z = 500.0;
            for _ in 0..ticks {
                let input = PitchInput { gas, weight_shift, top_speed: MAX_SPEED, ..default() };
                let _ = s.step_with_pitch(&mut z, [None; 2], input, 686.0, 1.0 / 60.0);
            }
        };
        let mut s = airborne(0.1);
        s.carried = true;
        step(&mut s, 0.0, -1.0, 60);
        assert!(s.pitch < 0.2, "{}", s.pitch.to_degrees());
        step(&mut s, 0.0, 0.0, 1);
        step(&mut s, 0.0, -1.0, 60);
        assert!(s.pitch > 0.5, "{}", s.pitch.to_degrees());
    }

    #[test]
    fn under_handling_lean_follows_speed_and_the_launch_is_calmer() {
        let lean = |v: f32| {
            let rate = handling().turn_rate(turn_rate(v, DEFAULT_TOP_SPEED), v, 686.0);
            (v * rate / 686.0).atan().to_degrees()
        };
        assert!(lean(97.0) < 6.0, "walking: {}", lean(97.0));
        assert!((17.0..23.0).contains(&lean(486.0)), "25 km/h: {}", lean(486.0));
        assert!((35.0..40.0).contains(&lean(1400.0)), "72 km/h: {}", lean(1400.0));

        let mut bank = Bank { handling: handling(), ..default() };
        let (mut pos, mut yaw, mut speed) = (Vec3::ZERO, 0.0, 0.0);
        let gas = RideControls { gas: 1.0, ..default() };
        let dt = 1.0 / 60.0;
        for tick in 1..=252 {
            let step = RideStep::new(gas, false, false, DEFAULT_TOP_SPEED, dt);
            bank.integrate_scaled(686.0, &mut pos, &mut yaw, &mut speed, step);
            if tick == 60 {
                assert!((500.0..650.0).contains(&speed), "{speed}");
            }
        }
        assert!(speed > 0.93 * DEFAULT_TOP_SPEED, "{speed}");
    }

    /// Brakes full from `speed` with the stick at `weight_shift`, until the bike has stood for a
    /// second and a half. The highest lift in degrees, the seconds the rear was up, and the lift
    /// at the end, and the time up while still moving. Nobody is thrown. The bike has the vehicle
    /// mod's springs: stock ones leave a falling road at speed, and a bike in the air may go over.
    fn full_stoppie(weight_shift: f32, speed: f32, slope: f32) -> (f32, f32, f32, f32) {
        let dt = 1.0 / 60.0;
        let mut s = Suspension { comp: SAG, handling: handling(), grade: slope, pitch: slope, ..default() };
        (s.feel.stiffness, s.feel.damping, s.feel.travel) = (0.95, 1.1, 1.25);
        (s.feel.rough_absorption, s.feel.air_pitch, s.feel.air_gravity) = (0.7, 1.1, 0.9);
        s.vz = speed * slope.tan();
        let (mut z, mut base) = (0.0, 0.0);
        let mut input = PitchInput { brake: 1.0, weight_shift, speed, top_speed: DEFAULT_TOP_SPEED, ..default() };
        let (mut most, mut up, mut stood) = (0.0_f32, 0.0, 0.0);
        let mut moving = 0.0;
        while stood < 1.5 {
            // Match the axle probes and the brake share at the start of the drive step.
            let rise = s.half_wheelbase_u() * s.pitch.cos() * slope.tan();
            let brake = input.brake * s.brake_share();
            let next = next_speed(input.speed, 0.0, brake, false, input.top_speed, dt);
            // The road rises or falls under the bike as it moves on.
            base += next * dt * slope.tan();
            let road = [Some(base + rise), Some(base - rise)];
            let out = s.step_with_pitch(&mut z, road, input, 686.0, dt);
            assert_eq!(out.flip, None, "stick {weight_shift} from {speed} on {slope}: {} u/s", input.speed);
            assert!(!out.landing_crash, "stick {weight_shift} from {speed} on {slope}");
            most = most.max(-s.rel_pitch().to_degrees());
            up += if s.is_stoppie() { dt } else { 0.0 };
            moving += if s.is_stoppie() && input.speed > 0.0 { dt } else { 0.0 };
            stood += if input.speed <= 0.0 { dt } else { 0.0 };
            input.speed = next;
        }
        (most, up, -s.rel_pitch().to_degrees(), moving)
    }

    #[test]
    fn a_stoppie_to_a_stop_comes_down_by_itself() {
        for weight_shift in [0.0, 0.5, 1.0] {
            for speed in [400.0, 700.0, 1320.0, 2200.0] {
                for slope in [-0.15, 0.0, 0.15] {
                    let (_, _, end, _) = full_stoppie(weight_shift, speed, slope);
                    assert!(end.abs() < 3.0, "stick {weight_shift} from {speed} on {slope}: {end}");
                }
            }
        }
        // Letting the brake go on the last metres does not tip it over either.
        let mut s = Suspension { handling: handling(), pitch_mode: PitchMode::Stoppie, pitch: -60_f32.to_radians(), ..default() };
        let mut z = s.half_wheelbase_u() * s.pitch.sin().abs();
        let input = PitchInput { weight_shift: 1.0, speed: 150.0, top_speed: DEFAULT_TOP_SPEED, ..default() };
        for _ in 0..90 {
            assert_eq!(s.step_with_pitch(&mut z, [Some(0.0); 2], input, 686.0, 1.0 / 60.0).flip, None);
        }
        assert_eq!(s.pitch_mode, PitchMode::Grounded);
    }

    #[test]
    fn at_speed_a_stoppie_stands_high_and_the_stick_back_ends_it() {
        for (weight_shift, high) in [(0.0, 45.0), (1.0, 65.0)] {
            let mut s = Suspension { comp: SAG, handling: handling(), ..default() };
            assert!((s.stoppie_most(weight_shift, 700.0).to_degrees() - high).abs() < 0.01);
            assert!(s.stoppie_most(weight_shift, 200.0) < s.stoppie_balance(weight_shift));
            let mut z = 0.0;
            let mut input = PitchInput { brake: 1.0, weight_shift, speed: 1300.0, top_speed: DEFAULT_TOP_SPEED, ..default() };
            for _ in 0..120 {
                assert_eq!(s.step_with_pitch(&mut z, [Some(0.0); 2], input, 686.0, 1.0 / 60.0).flip, None);
            }
            let lift = -s.rel_pitch().to_degrees();
            assert!((lift - high).abs() < 3.0, "stick {weight_shift}: {lift}");
            input.weight_shift = -1.0;
            for _ in 0..90 {
                assert_eq!(s.step_with_pitch(&mut z, [Some(0.0); 2], input, 686.0, 1.0 / 60.0).flip, None);
            }
            assert!(-s.rel_pitch().to_degrees() < 10.0, "stick back: {}", s.rel_pitch().to_degrees());
        }
    }

    #[test]
    fn a_stoppie_lasts_longer_than_plain_braking() {
        // From 68 km/h, where the brakes alone stop the bike in 0.9 s.
        let (high, up, _, moving) = full_stoppie(1.0, 1320.0, 0.0);
        assert!(moving > 1320.0 / BRAKE_DECEL, "{moving} s while moving");
        assert!(up > 1.3 && high > 50.0, "{up} s, {high} degrees");
        let mut s = Suspension { handling: handling(), pitch_mode: PitchMode::Stoppie, pitch: -0.5, ..default() };
        assert_eq!(s.brake_share(), STOPPIE_BRAKE);
        s.handling.lift = 0.0;
        assert_eq!(s.brake_share(), 1.0, "a bike without a mod's handling brakes as it did");
        s.handling = handling();
        s.pitch = 0.0;
        assert_eq!(s.brake_share(), 1.0, "both wheels down");
    }

    #[test]
    fn under_handling_the_keys_can_ask_for_a_wheelie_and_a_stoppie() {
        use bevy::ecs::system::RunSystemOnce;
        fn keyed(input: ControlInput) -> (RideControls, RideControls) {
            let controls = RideControls::read(&input);
            (controls.with_own_keys(&input, false), controls.with_own_keys(&input, true))
        }
        let read = |keys: &[KeyCode]| {
            let mut world = World::new();
            world.init_resource::<crate::bindings::Bindings>();
            world.init_resource::<ButtonInput<MouseButton>>();
            let mut held = ButtonInput::<KeyCode>::default();
            for key in keys {
                held.press(*key);
            }
            world.insert_resource(held);
            world.run_system_once(keyed).unwrap()
        };
        // In the air W and S pitch the bike as they did; Run still leans back over W.
        assert_eq!(read(&[KeyCode::KeyW]).1.weight_shift, 1.0);
        assert_eq!(read(&[KeyCode::KeyS]).1.weight_shift, -1.0);
        assert_eq!(read(&[KeyCode::KeyW, KeyCode::ShiftLeft]).1.weight_shift, -1.0);
        let read = |keys: &[KeyCode]| read(keys).0;
        let wheelie = read(&[KeyCode::KeyW, KeyCode::ShiftLeft]);
        assert_eq!((wheelie.gas, wheelie.weight_shift), (1.0, -1.0));
        assert_eq!(read(&[KeyCode::KeyW]).weight_shift, 0.0);
        assert_eq!(read(&[KeyCode::KeyS]).weight_shift, -1.0);
        let stoppie = read(&[KeyCode::KeyS, KeyCode::ControlLeft]);
        assert_eq!((stoppie.brake, stoppie.weight_shift), (1.0, 1.0));
        // A co-op guest at the bars asks the host for one the same way.
        let mut world = World::new();
        world.init_resource::<crate::bindings::Bindings>();
        world.init_resource::<ButtonInput<MouseButton>>();
        world.init_resource::<PlayerSeat>();
        let mut held = ButtonInput::<KeyCode>::default();
        held.press(KeyCode::KeyW);
        world.insert_resource(held);
        let root = world.spawn_empty().id();
        let mut ride = RideToggle { coop_guest: true, handling: handling(), ..default() };
        ride.set_local_pillion(Some(root), None);
        world.insert_resource(ride);
        world.run_system_once(read_controls).unwrap();
        assert_eq!(world.resource::<RideToggle>().rider_weight(), 0.0);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ShiftLeft);
        world.run_system_once(read_controls).unwrap();
        let ride = world.resource::<RideToggle>();
        assert_eq!((ride.bike_input().0, ride.rider_weight()), (1.0, -1.0));
        // And the bike does both with what the keys send; a controller sends the same numbers.
        for (controls, speed, nose_up) in [(wheelie, 200.0, true), (stoppie, 1200.0, false)] {
            let mut s = Suspension { comp: SAG, handling: handling(), ..default() };
            let mut z = 0.0;
            let input = PitchInput {
                gas: controls.gas,
                brake: controls.brake,
                weight_shift: controls.weight_shift,
                speed,
                top_speed: DEFAULT_TOP_SPEED,
                ..default()
            };
            assert!(!handled_ride(&mut s, &mut z, input, 45));
            let lift = s.rel_pitch().to_degrees();
            assert_eq!(lift > 0.0, nose_up, "{lift}");
            assert!(lift.abs() > 8.0, "{lift}");
        }
    }

    #[test]
    fn a_landing_bike_rolls_over_an_edge_but_not_through_a_wall() {
        for (half_height, clearance, blocked) in [
            (20.0, STEP_HEIGHT, true),
            (20.0, LANDING_CLEARANCE, false),
            (60.0, LANDING_CLEARANCE, true),
        ] {
            let mut phys = PhysState::default();
            let centre = [102.0, 0.0, half_height];
            assert!(phys.world.add_static_box(503, centre, [2.0, 100.0, half_height]));
            let (mut pos, mut yaw, mut speed) = (Vec3::X * 35.0, 0.0, MAX_SPEED);
            let sweep = constrain_with_pillion(
                &mut phys,
                (Vec3::ZERO, 0.0),
                &mut pos,
                &mut yaw,
                &mut speed,
                ([None, None], 0, clearance, 0.0),
                &mut 0.0,
            );
            assert_eq!(matches!(sweep, Sweep::Hit(..)), blocked, "{half_height} {clearance}: {sweep:?}");
        }
    }

    #[test]
    fn attack_drives_and_zoom_brakes_while_mounted() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .add_plugins(CodemodRidePlugin)
            .init_resource::<Time<Fixed>>()
            .add_systems(
                Update,
                crate::control::read_controls
                    .in_set(PlaySet::Input)
                    .after(read_controls),
            )
            .init_resource::<Time>()
            .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
            .init_resource::<PlayerSeat>()
            .init_resource::<PlayerControl>()
            .init_resource::<PhysState>()
            .init_resource::<Target>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 50.0,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            });
        let root = {
            let world = app.world_mut();
            let root = world
                .spawn((
                    Transform::from_xyz(100.0, 0.0, 0.0).with_scale(Vec3::splat(70.0)),
                    Visibility::Inherited,
                ))
                .id();
            let rider = world.spawn((Transform::from_xyz(0.0, 0.8, 0.0), ChildOf(root))).id();
            let wheel_f = world.spawn((Transform::from_xyz(0.75, 0.33, 0.0), ChildOf(root))).id();
            let wheel_r = world.spawn((Transform::from_xyz(-0.75, 0.33, 0.0), ChildOf(root))).id();
            world.entity_mut(root).insert(RideMesh {
                rider,
                seat_rear: None,
                steer: None,
                grip_l: None,
                grip_r: None,
                peg_l: None,
                peg_r: None,
                wheel_f: Some(wheel_f),
                wheel_r: Some(wheel_r),
                display_name: None,
                stand: None,
            });
            root
        };
        assert_eq!(
            console_reply(app.world_mut(), "mount".into()),
            "bike: mounted"
        );
        // Wheelbase is measured from wheel_f / wheel_r node distance (1.50 m).
        assert!(
            (app.world()
                .resource::<RideToggle>()
                .mounted
                .as_ref()
                .unwrap()
                .suspension
                .wheelbase_m
                - 1.50)
                .abs()
                < 1e-4
        );
        let _ = root;

        // Attack (LMB = Control::Use) drives gas; weapons cannot fire or draw while riding.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();
        let ctrl = app
            .world()
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .controls;
        assert_eq!(ctrl.gas, 1.0);
        assert_eq!(ctrl.brake, 0.0);
        assert!(!app.world().resource::<PlayerControl>().trigger);
        assert!(!app.world().resource::<PlayerControl>().weapon_out);
        let v = next_speed(0.0, ctrl.gas, ctrl.brake, false, MAX_SPEED, MAX_DT);
        assert!(v > 0.0, "attack must accelerate mounted bike");

        // Zoom/aim (RMB = Control::Block) brakes; does not enter aim mode while riding.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        app.update();
        let ctrl = app
            .world()
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .controls;
        assert_eq!(ctrl.gas, 0.0);
        assert_eq!(ctrl.brake, 1.0);
        assert!(!app.world().resource::<PlayerControl>().aiming);
        let v_braked = next_speed(400.0, ctrl.gas, ctrl.brake, false, MAX_SPEED, MAX_DT);
        let v_coast = next_speed(400.0, 0.0, 0.0, false, MAX_SPEED, MAX_DT);
        assert!(v_braked < v_coast, "zoom/block must brake mounted bike");

        // Shared vehicle keyboard controls: W = gas, S = brake/reverse, Space = handbrake.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Right);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyW);
        app.update();
        let ctrl = app
            .world()
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .controls;
        assert_eq!(ctrl.gas, 1.0);
        assert_eq!(ctrl.brake, 0.0);
        assert_eq!(ctrl.weight_shift, 1.0);

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyW);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyS);
        app.update();
        let ctrl = app
            .world()
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .controls;
        assert_eq!(ctrl.gas, 0.0);
        assert_eq!(ctrl.brake, 1.0);
        assert_eq!(ctrl.weight_shift, -1.0);

        // LMB + S keeps W/S as pure weight shift (no brake interference during wheelies).
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();
        let ctrl = app
            .world()
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .controls;
        assert_eq!(ctrl.gas, 1.0);
        assert_eq!(ctrl.brake, 0.0);
        assert_eq!(ctrl.weight_shift, -1.0);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyS);

        // Space engages rear handbrake on keyboard.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        assert!(
            app.world()
                .resource::<RideToggle>()
                .mounted
                .as_ref()
                .unwrap()
                .controls
                .handbrake
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Space);

        // Analog gamepad triggers (RT=gas, LT=brake), RB=handbrake, and left stick Y (weight shift).
        app.world_mut()
            .resource_mut::<crate::bindings::Bindings>()
            .device = crate::bindings::InputDevice::Controller;
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        {
            let mut g = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            g.analog_mut().set(GamepadButton::RightTrigger2, 0.45);
            g.analog_mut().set(GamepadButton::LeftTrigger2, 0.60);
            g.digital_mut().press(GamepadButton::RightTrigger);
            g.analog_mut().set(GamepadAxis::LeftStickY, -0.5);
        }
        app.update();
        let ctrl = app
            .world()
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .controls;
        assert!((ctrl.gas - 0.45).abs() < 1e-4, "gas={}", ctrl.gas);
        assert!((ctrl.brake - 0.60).abs() < 1e-4, "brake={}", ctrl.brake);
        assert!(ctrl.handbrake, "RB must engage handbrake on gamepad");
        assert!(ctrl.weight_shift < -0.2, "weight_shift={}", ctrl.weight_shift);

        // A code mod holds the bike: none of it reaches it, and the handbrake is on. A guest's
        // controls for the host are read by the same call.
        for own_keys in [false, true] {
            app.world_mut().resource_mut::<RideToggle>().handling.lift = f32::from(u8::from(own_keys));
            assert!(app.world_mut().resource_mut::<ControlConsumeState>().consume_control("doors", "ride"));
            app.update();
            let ctrl = app.world().resource::<RideToggle>().mounted.as_ref().unwrap().controls;
            assert_eq!(ctrl, RideControls { handbrake: true, ..default() });
            assert_eq!(next_speed(0.0, ctrl.gas, ctrl.brake, true, MAX_SPEED, MAX_DT), 0.0, "it stays where it is");
            app.world_mut().resource_mut::<ControlConsumeState>().clear_frame();
            app.update();
            let ctrl = app.world().resource::<RideToggle>().mounted.as_ref().unwrap().controls;
            assert!(ctrl.gas > 0.0, "the controls are back the next frame");
        }
    }

    #[test]
    fn landing_thresholds_kick_or_crash_and_console_wheelie_lifts_to_25_deg() {
        // Hard landing between 3 and 7 rad/s compresses suspension and kicks camera without crash.
        let mut s = Suspension::default();
        let mut z = 0.0;
        s.force_wheelie(&mut z, 0.08);
        s.peak_rel_pitch = 0.35;
        s.pitch_rate = -4.5;
        let out = s.step_with_pitch(
            &mut z,
            [Some(0.0); 2],
            PitchInput {
                top_speed: MAX_SPEED,
                ..default()
            },
            686.0,
            MAX_DT,
        );
        assert!(!out.landing_crash);
        assert!(out.landing_kick > 0.0 && out.landing_rate > LAND_SOFT_PITCH_RATE);

        // Landing > LAND_CRASH_PITCH_RATE (11 rad/s since 12-17) crashes.
        let mut s2 = Suspension::default();
        let mut z2 = 0.0;
        s2.force_wheelie(&mut z2, 0.08);
        s2.peak_rel_pitch = 0.35;
        s2.pitch_rate = -12.5;
        let out2 = s2.step_with_pitch(
            &mut z2,
            [Some(0.0); 2],
            PitchInput {
                top_speed: MAX_SPEED,
                ..default()
            },
            686.0,
            MAX_DT,
        );
        assert!(out2.landing_crash);

        // Landing with bike leaned > 20 deg crashes even at gentle pitch rate.
        let mut s3 = Suspension::default();
        let mut z3 = 0.0;
        s3.force_wheelie(&mut z3, 0.05);
        s3.peak_rel_pitch = 0.35;
        s3.pitch_rate = -2.0;
        let out3 = s3.step_with_pitch(
            &mut z3,
            [Some(0.0); 2],
            PitchInput {
                top_speed: MAX_SPEED,
                lean: 22.0_f32.to_radians(),
                ..default()
            },
            686.0,
            MAX_DT,
        );
        assert!(out3.landing_crash);

        // Clutch pop triggers within 0.2 s of releasing brake, not after.
        let mut assist = DriveAssist::default();
        let (_, pop0) = assist.step(
            200.0,
            RideControls {
                brake: 1.0,
                ..default()
            },
            0.05,
        );
        assert!(!pop0);
        let (_, pop1) = assist.step(200.0, RideControls::default(), 0.05);
        assert!(!pop1);
        let (_, pop2) = assist.step(
            200.0,
            RideControls {
                gas: 1.0,
                ..default()
            },
            0.05,
        );
        assert!(pop2, "clutch pop must engage within 0.2 s of brake release");

        // While up: steering authority x0.4 and lean limited to 15 deg.
        let mut bank_up = Bank::default();
        let (mut pos_up, mut yaw_up, mut speed_up) = (Vec3::ZERO, 0.0, 500.0);
        let steer_ctrl = RideControls {
            gas: 1.0,
            steer: 1.0,
            ..default()
        };
        for _ in 0..60 {
            bank_up.integrate_scaled(
                686.0,
                &mut pos_up,
                &mut yaw_up,
                &mut speed_up,
                RideStep::new(steer_ctrl, false, true, MAX_SPEED, 1.0 / 60.0),
            );
        }
        assert!(
            bank_up.angle.abs() <= WHEELIE_LEAN_LIMIT + 1e-4,
            "lean exceeded 15 deg while up: {}",
            bank_up.angle.to_degrees()
        );

        // Console `bike wheelie` forces a 25 deg lift and chase camera pitches 30% with the bike.
        let mut world = World::new();
        world.init_resource::<RideToggle>();
        world.init_resource::<PlayerControl>();
        world.init_resource::<PlayerSeat>();
        world.init_resource::<PhysState>();
        world.insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 50.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        });
        let root = world
            .spawn((Transform::from_xyz(100.0, 0.0, 0.0), Visibility::Inherited))
            .id();
        let rider = world.spawn((Transform::from_xyz(0.0, 45.0, 0.0), ChildOf(root))).id();
        world.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: None,
            grip_l: None,
            grip_r: None,
            peg_l: None,
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });
        assert_eq!(console_reply(&mut world, "mount".into()), "bike: mounted");
        let reply = console_reply(&mut world, "wheelie".into());
        assert!(reply.contains("25.0"), "{reply}");
        let pitch = world
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .suspension
            .pitch;
        assert!((pitch.to_degrees() - CONSOLE_WHEELIE_DEG).abs() < 1e-4);

        let mut phys = PhysState::default();
        let player = *world.resource::<Player>();
        let mut cam_level = Transform::default();
        let mut cam_up = Transform::default();
        {
            let mut ride = world.resource_mut::<RideToggle>();
            ride.mounted.as_mut().unwrap().suspension.pitch = 0.0;
            ride.camera(&mut phys, &player, true, 1.0 / 60.0, &mut cam_level, None);
            ride.mounted.as_mut().unwrap().suspension.pitch = CONSOLE_WHEELIE_DEG.to_radians();
            ride.camera(&mut phys, &player, true, 1.0 / 60.0, &mut cam_up, None);
        }
        let fwd_level = cam_level.rotation * Vec3::NEG_Z;
        let fwd_up = cam_up.rotation * Vec3::NEG_Z;
        let pitch_level = fwd_level.y.asin().to_degrees();
        let pitch_up = fwd_up.y.asin().to_degrees();
        assert!(
            ((pitch_up - pitch_level) - CHASE_PITCH_SHARE * CONSOLE_WHEELIE_DEG).abs() < 0.5,
            "pitch_up={pitch_up} pitch_level={pitch_level}"
        );
    }

    #[test]
    fn the_follow_camera_stays_put_as_the_bike_leans() {
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        let player = *w.resource::<Player>();
        let mut ride = w.resource_mut::<RideToggle>();
        let mut seen = Vec::new();
        for degrees in [0.0_f32, 35.0, -35.0] {
            let m = ride.mounted.as_mut().expect("riding");
            let forward = Quat::from_rotation_z(m.drawn_yaw()) * Vec3::X;
            let lean = Quat::from_axis_angle(forward, degrees.to_radians());
            m.pose.eye = m.pos + lean * (Vec3::Z * 130.0 - forward * 10.0);
            m.chase = None;
            let mut view = Transform::default();
            ride.camera(&mut PhysState::default(), &player, true, 1.0 / 60.0, &mut view, None);
            seen.push(view);
        }
        for view in &seen[1..] {
            let moved = view.translation.distance(seen[0].translation);
            let turned = view.rotation.angle_between(seen[0].rotation);
            assert!(moved < 0.1 && turned < 0.01, "moved {moved}, turned {turned}");
        }
    }

    fn air_test_scene() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .add_plugins(CodemodRidePlugin)
            .init_resource::<Time<Fixed>>()
            .init_resource::<PlayerControl>()
            .init_resource::<PlayerSeat>()
            .init_resource::<PhysState>()
            .insert_resource(Player {
                heading: 0.0,
                pitch: 0.0,
                eye_height: 50.0,
                feet: [0.0; 3],
                body_eye: None,
                body_view: None,
                placed: None,
            });
        let w = app.world_mut();
        assert!(w.resource_mut::<PhysState>().world.add_static_box(
            900,
            [0., 0., -5.],
            [5000., 5000., 5.]
        ));
        let tf = Transform::from_xyz(0., 0., 0.).with_scale(Vec3::splat(70.));
        let root = w.spawn((tf, Visibility::Inherited)).id();
        let rider = w
            .spawn((Transform::from_xyz(0., 40. / 70., 0.), ChildOf(root)))
            .id();
        w.entity_mut(root).insert(RideMesh {
            rider,
            seat_rear: None,
            steer: None,
            grip_l: None,
            grip_r: None,
            peg_l: None,
            peg_r: None,
            wheel_f: None,
            wheel_r: None,
            display_name: None,
            stand: None,
        });
        assert_eq!(console_reply(w, "mount".into()), "bike: mounted");
        w.flush();
        (app, root)
    }

    fn step_air_scene(w: &mut World, controls: RideControls) {
        if let Some(m) = w.resource_mut::<RideToggle>().mounted.as_mut() {
            m.controls = controls;
        }
        w.resource_mut::<Time<Fixed>>()
            .advance_by(std::time::Duration::from_secs_f32(1. / 60.));
        w.run_schedule(FixedUpdate);
    }

    #[test]
    fn ride_menu_local_bike_releases_before_the_first_live_step() {
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        w.insert_resource(State::new(PlayState::Menu));
        // No other players. A solo menu neither steps nor erases the held sample.
        step_air_scene(w, RideControls { gas: 0.5, ..default() });
        assert_eq!(w.resource::<RideToggle>().mounted.as_ref().unwrap().controls.gas, 0.5);
        w.insert_resource(crate::coop_hold::CoopHold::of(&[false], true));
        step_air_scene(w, RideControls { gas: 1.0, steer: -1.0, weight_shift: 1.0, ..default() });
        assert_eq!(w.resource::<RideToggle>().mounted.as_ref().unwrap().controls, RideControls::default());
        w.insert_resource(State::new(PlayState::Playing));
        step_air_scene(w, RideControls { gas: 0.75, ..default() });
        assert_eq!(w.resource::<RideToggle>().mounted.as_ref().unwrap().controls.gas, 0.75);
    }

    #[test]
    fn wobble_uses_the_riders_throttle_through_a_cut_at_any_display_rate() {
        use std::time::Duration;

        // Two seconds at a fixed 64 Hz, including a frame with no virtual time.
        for (fps, hitch) in [(30_u64, false), (60, false), (144, false), (60, true)] {
            for gas in [0.0, 1.0] {
                let (mut app, _) = air_test_scene();
                app.add_plugins(bevy::time::TimePlugin);
                let world = app.world_mut();
                world.insert_resource(Time::<Fixed>::from_hz(64.0));
                let mut ride = world.resource_mut::<RideToggle>();
                let limits = [100.0, 400.0];
                ride.set_wobble(limits);
                let m = ride.mounted.as_mut().unwrap();
                m.speed = 900.0;
                m.throttle_cut = 0.4;
                m.controls = RideControls { gas, ..default() };
                m.wobble.hit(400.0, limits, true);
                let mut elapsed = 0;
                for frame in 1..=2 * fps {
                    if hitch && (2..=15).contains(&frame) {
                        continue;
                    }
                    let end = frame * 1_000_000_000 / fps;
                    let dt = Duration::from_nanos(end - elapsed);
                    elapsed = end;
                    world.resource_mut::<Time<bevy::time::Virtual>>().advance_by(dt);
                    world.run_schedule(RunFixedMainLoop);
                    if frame == fps / 2 {
                        let before = world.resource::<RideToggle>().mounted.as_ref().unwrap().wobble;
                        assert!(before.lean().abs() > 0.01);
                        world.resource_mut::<Time<bevy::time::Virtual>>().advance_by(Duration::ZERO);
                        world.run_schedule(RunFixedMainLoop);
                        let after = world.resource::<RideToggle>().mounted.as_ref().unwrap().wobble;
                        assert_eq!((after.lean(), after.bars()), (before.lean(), before.bars()));
                    }
                }
                assert_eq!(world.resource::<RideToggle>().is_mounted(), gas == 0.0, "{fps} fps, gas {gas}");
            }
        }
    }

    /// The plugin's own schedules at uneven frame times: a ridden bike at speed moves with each frame's time, none
    /// standing still between steps, and the shift the camera adds is the drawn bike's.
    #[test]
    fn a_ridden_bike_at_speed_moves_with_the_time_of_each_frame() {
        use std::time::Duration;

        let (mut app, root) = air_test_scene();
        app.add_plugins(bevy::time::TimePlugin);
        let w = app.world_mut();
        w.insert_resource(Time::<Fixed>::from_hz(60.0));
        w.resource_mut::<RideToggle>().mounted.as_mut().expect("riding").speed = 900.0;
        let mut last: Option<Vec2> = None;
        let frames = [7u64, 16, 33, 7, 7, 16, 7, 33, 16, 7];
        for (frame, ms) in frames.into_iter().cycle().take(80).enumerate() {
            let dt = Duration::from_millis(ms);
            let gas = RideControls { gas: 1.0, ..default() };
            w.resource_mut::<RideToggle>().mounted.as_mut().expect("riding").controls = gas;
            w.resource_mut::<Time<bevy::time::Virtual>>().advance_by(dt);
            w.run_schedule(RunFixedMainLoop);
            let at = Vec3::from_array(space::to_game(w.get::<Transform>(root).unwrap().translation));
            let m = w.resource::<RideToggle>().mounted.as_ref().expect("still riding");
            // The first frames put the bike on the ground and give it its steps.
            if frame >= 20 {
                let rate = last.unwrap().distance(at.truncate()) / dt.as_secs_f32();
                assert!(m.speed > 600.0, "frame {frame}: at speed, {}", m.speed);
                assert!((rate / m.speed - 1.0).abs() < 0.15, "frame {frame} ({ms} ms): {rate} u/s at {}", m.speed);
                assert!(at.distance(m.pos + m.draw_shift) < 0.1, "frame {frame}: {at} {} {}", m.pos, m.draw_shift);
            }
            last = Some(at.truncate());
        }
    }

    #[test]
    fn air_s_held_rotates_nose_up_through_360_and_stays_mounted() {
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        let reply = console_reply(w, "launch 200 1100".into());
        assert!(reply.contains("launched"), "{reply}");
        w.flush();

        let hold_s = RideControls {
            weight_shift: -1.0,
            ..default()
        };
        let mut saw_upside_down = false;
        let mut max_pitch = 0.0_f32;
        let mut max_rate = 0.0_f32;
        let mut max_flips = 0_u32;
        for _ in 0..95 {
            step_air_scene(w, hold_s);
            let ride = w.resource::<RideToggle>();
            let m = ride
                .mounted
                .as_ref()
                .expect("rider must stay mounted through full 360 flip in air");
            if !m.suspension.airborne() {
                break;
            }
            if m.suspension.pitch.cos() < -0.5 {
                saw_upside_down = true;
            }
            max_pitch = max_pitch.max(m.suspension.pitch);
            max_rate = max_rate.max(m.suspension.pitch_rate.abs());
            max_flips = max_flips.max(m.air_flips);
        }
        assert!(saw_upside_down, "bike should pass through upside-down");
        assert!(
            max_pitch >= std::f32::consts::TAU,
            "holding S in air must rotate nose-up through 360 deg, got {:.1} deg",
            max_pitch.to_degrees()
        );
        assert!(max_flips >= 1, "expected at least 1 flip, got {max_flips}");
        assert!(
            max_rate <= AIR_MAX_PITCH_RATE + 1e-3,
            "pitch rate {:.1} deg/s exceeded max",
            max_rate.to_degrees()
        );

        // Holding W in air rotates nose-down through -360 deg and stays mounted.
        let (mut app_w, _) = air_test_scene();
        let ww = app_w.world_mut();
        console_reply(ww, "launch 200 1100".into());
        ww.flush();
        let hold_w = RideControls {
            weight_shift: 1.0,
            ..default()
        };
        let mut min_pitch = 0.0_f32;
        for _ in 0..95 {
            step_air_scene(ww, hold_w);
            let m = ww
                .resource::<RideToggle>()
                .mounted
                .as_ref()
                .expect("rider must stay mounted through front flip in air");
            if !m.suspension.airborne() {
                break;
            }
            min_pitch = min_pitch.min(m.suspension.pitch);
        }
        assert!(
            min_pitch <= -std::f32::consts::TAU,
            "holding W in air must rotate nose-down through -360 deg, got {:.1} deg",
            min_pitch.to_degrees()
        );
    }

    // Set a flying bike onto flat ground at this pitch, as rising ground does when the
    // bike moves over it: the contact is already there when the pitch step starts.
    fn touch_down_at(degrees: f32, controls: RideControls) -> (App, Entity) {
        let (mut app, root) = air_test_scene();
        let w = app.world_mut();
        for _ in 0..30 {
            step_air_scene(w, RideControls::default());
        }
        let rest = w.resource::<RideToggle>().mounted.as_ref().unwrap().pos.z;
        let reply = console_reply(w, "launch 200 1100".into());
        assert!(reply.contains("launched"), "{reply}");
        w.flush();
        for _ in 0..10 {
            step_air_scene(w, RideControls::default());
        }
        {
            let mut ride = w.resource_mut::<RideToggle>();
            let m = ride.mounted.as_mut().unwrap();
            assert!(m.suspension.airborne());
            m.pos.z = rest;
            m.suspension.vz = -300.0;
            m.suspension.pitch = degrees.to_radians();
            m.suspension.pitch_rate = 0.0;
        }
        step_air_scene(w, controls);
        (app, root)
    }

    #[test]
    fn air_touchdown_after_a_loop_is_judged_on_the_flown_pitch() {
        // 465 deg is one loop and 105 more. Eased toward the ground first, it read as
        // nearly level and counted as a clean landing.
        let (mut app, root) = touch_down_at(465.0, RideControls::default());
        let w = app.world_mut();
        for _ in 0..3 {
            if w.resource::<RideToggle>().mounted.is_some() {
                step_air_scene(w, RideControls::default());
            }
        }
        let ride = w.resource::<RideToggle>();
        assert!(
            ride.mounted.is_none(),
            "105 deg past level must throw the rider"
        );
        assert!(ride.downed.contains_key(&root));
    }

    #[test]
    fn air_touchdown_near_level_after_a_loop_is_clean_without_a_jump() {
        let back_and_gas = RideControls {
            gas: 1.0,
            weight_shift: -1.0,
            ..default()
        };
        for (degrees, controls) in [
            (345.0_f32, RideControls::default()),
            (375.0, RideControls::default()),
            (375.0, back_and_gas),
        ] {
            let (mut app, _) = touch_down_at(degrees, controls);
            let w = app.world_mut();
            let attitude = |w: &World| {
                let ride = w.resource::<RideToggle>();
                let m = ride
                    .mounted
                    .as_ref()
                    .expect("a near level landing keeps the rider");
                (m.suspension.pitch, m.suspension.pitch_rate)
            };
            // The same attitude as flown, with the full turn taken off.
            let (landed, rate) = attitude(w);
            assert!(
                (landed - (degrees - 360.0).to_radians()).abs() < 1e-3,
                "{degrees}: landed at {}",
                landed.to_degrees()
            );
            assert!(rate.abs() < 1.0, "{degrees}: rate {rate}");
            let mut last = landed;
            for _ in 0..90 {
                step_air_scene(w, RideControls::default());
                let (now, _) = attitude(w);
                assert!(
                    (now - last).abs() < 6_f32.to_radians(),
                    "{degrees}: pitch jumped {} to {}",
                    last.to_degrees(),
                    now.to_degrees()
                );
                last = now;
            }
            assert!(
                last.abs() < 2_f32.to_radians(),
                "{degrees}: ended at {}",
                last.to_degrees()
            );
        }
    }

    #[test]
    fn a_wheel_that_touches_past_a_whole_turn_leaves_the_flown_pitch_alone() {
        // Measured: 92 degrees past a whole back flip. A fifth of the way back to the road is
        // the whole turn, with the wheel off the ground again and nobody to judge it.
        let flown = 452_f32.to_radians();
        let mut s = Suspension { pitch: flown, handling: handling(), ..default() };
        let mut z = 40.0;
        let input = PitchInput { speed: 1800.0, top_speed: MAX_SPEED, flying: true, ..default() };
        let _ = s.step_with_pitch(&mut z, [Some(0.0); 2], input, 686.0, 1.0 / 64.0);
        assert!((s.pitch - flown).abs() < 1e-3, "{}", s.pitch.to_degrees());
        assert!(!s.airborne(), "the touchdown is seen");
    }

    #[test]
    fn a_back_flip_turns_no_faster_through_its_touchdown_than_it_spins() {
        let air = 1.5;
        let most = AIR_MAX_PITCH_RATE * air / 60.0 + 1e-3;
        let (mut thrown, mut kept) = (0, 0);
        // A whole turn and up to 120 degrees either side of it, touching down at any point of a step.
        for degrees in (240..=480).step_by(8) {
            let (mut app, _) = air_test_scene();
            let w = app.world_mut();
            for _ in 0..30 {
                step_air_scene(w, RideControls::default());
            }
            w.resource_mut::<RideToggle>().handling = RideHandling { air, ..handling() };
            let rest = w.resource::<RideToggle>().mounted.as_ref().unwrap().pos.z;
            let reply = console_reply(w, "launch 900 1100".into());
            assert!(reply.contains("launched"), "{reply}");
            w.flush();
            step_air_scene(w, RideControls::default());
            let mut last = {
                let mut ride = w.resource_mut::<RideToggle>();
                let m = ride.mounted.as_mut().unwrap();
                assert!(m.suspension.airborne());
                m.pos.z = rest + 90.0;
                m.suspension.vz = -690.0;
                m.suspension.pitch = (degrees as f32).to_radians();
                m.suspension.pitch_rate = 500_f32.to_radians();
                m.suspension.pitch
            };
            let mut survived = true;
            for _ in 0..90 {
                step_air_scene(w, RideControls::default());
                let ride = w.resource::<RideToggle>();
                let Some(m) = &ride.mounted else {
                    assert!(wrap_angle(last).abs() > 50_f32.to_radians(),
                        "{degrees}: thrown at {}", wrap_angle(last).to_degrees());
                    survived = false;
                    break;
                };
                let now = m.suspension.pitch;
                let turned = wrap_angle(now - last).abs();
                assert!(turned <= most, "{degrees}: from {} to {} in one step", last.to_degrees(), now.to_degrees());
                last = now;
            }
            *if survived { &mut kept } else { &mut thrown } += 1;
        }
        assert!(thrown > 0 && kept > 0, "{thrown} thrown, {kept} kept");
    }

    // One first-person camera frame, as control.rs runs it: the view's pitch and the bike's.
    fn first_person_frame(w: &mut World, dt: f32) -> (f32, f32) {
        let mut view = Transform::default();
        w.resource_scope(|w, mut ride: Mut<RideToggle>| {
            w.resource_scope(|w, mut phys: Mut<PhysState>| {
                ride.camera(
                    &mut phys,
                    w.resource::<Player>(),
                    false,
                    dt,
                    &mut view,
                    None,
                );
            });
            let m = ride.mounted.as_ref().expect("still mounted");
            (m.fp_air_pitch, m.drawn_pitch())
        })
    }

    #[test]
    fn the_first_person_view_lies_along_a_hill_with_the_bike() {
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        for _ in 0..30 {
            step_air_scene(w, RideControls::default());
        }
        // Up, down, then flat again.
        for grade in [0.4_f32, -0.3, 0.0] {
            w.resource_mut::<RideToggle>().mounted.as_mut().unwrap().suspension.grade = grade;
            let (mut view, _) = first_person_frame(w, 0.016);
            assert!((view - grade).abs() > 0.05, "{grade}: it snapped to {view}");
            for _ in 0..300 {
                (view, _) = first_person_frame(w, 0.016);
            }
            assert!((view - grade).abs() < 0.001, "{grade}: {view}");
        }
    }

    #[test]
    fn the_bars_stay_in_the_first_person_view_through_a_stunt() {
        // Measured from a film's log: the grips, below the bike's nose as the rider's eye sees them.
        const GRIPS: f32 = 28.3;
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        for _ in 0..30 {
            step_air_scene(w, RideControls::default());
        }
        // The next frame with the bike lifted by `lift` degrees: how far the view tips.
        let frame = |w: &mut World, lift: f32| {
            let mut ride = w.resource_mut::<RideToggle>();
            let m = ride.mounted.as_mut().unwrap();
            m.draw_alpha = None;
            m.suspension.pitch = m.suspension.grade + lift.to_radians();
            first_person_frame(w, 0.016);
            w.resource::<RideToggle>().mounted.as_ref().unwrap().fp_tip.to_degrees()
        };
        assert_eq!(frame(w, -45.0), 0.0, "a bike without a mod's handling, as before");
        frame(w, 0.0);
        w.resource_mut::<RideToggle>().mounted.as_mut().unwrap().suspension.handling = handling();
        for (top, felt) in [(-45.0_f32, 6.0_f32), (-65.0, 6.0), (30.0, 10.0), (60.0, 10.0)] {
            // Up at 120 degrees a second, held, and down again.
            let rise = (top.abs() / 2.0) as usize;
            let lifts = (0..=rise).chain(std::iter::repeat_n(rise, 120)).chain((0..=rise).rev());
            let (mut last, mut held) = (0.0_f32, 0.0_f32);
            for (i, lift) in lifts.enumerate() {
                let lift = top * lift as f32 / rise as f32;
                let tip = frame(w, lift);
                let under = GRIPS + REST_PITCH.to_degrees() - lift + tip;
                assert!((1.0..27.0).contains(&under), "{top}: {under} under the middle at {lift}");
                assert!((tip - last).abs() < 4.0, "{top}: it jumped from {last} to {tip}");
                last = tip;
                if i == rise + 119 {
                    held = tip;
                }
            }
            assert!(((top - held).abs() - felt).abs() < 0.2, "{top}: some of the tilt is felt, {held}");
            for _ in 0..90 {
                last = frame(w, 0.0);
            }
            assert!(last.abs() < 0.1, "{top}: level again, {last}");
        }
        assert!(frame(w, 4.0).abs() < 1.0, "a small lift hardly moves it");
    }

    #[test]
    fn a_landing_on_one_wheel_keeps_the_bars_in_view() {
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        for _ in 0..30 {
            step_air_scene(w, RideControls::default());
        }
        for lift in [-40.0_f32, 40.0] {
            {
                let mut ride = w.resource_mut::<RideToggle>();
                let m = ride.mounted.as_mut().unwrap();
                m.draw_alpha = None;
                m.suspension.handling = handling();
                m.suspension.pitch = m.suspension.grade + lift.to_radians();
                // The last frame of a flight whose view had caught up with the bike.
                (m.fp_air_pitch, m.fp_tip) = (m.suspension.pitch, 0.0);
                (m.fp_flown, m.fp_landing) = (Some(m.suspension.pitch), None);
            }
            let mut last = lift;
            for i in 0..300 {
                first_person_frame(w, 0.016);
                let ride = w.resource::<RideToggle>();
                let m = ride.mounted.as_ref().unwrap();
                let view = (m.fp_air_pitch + m.fp_tip).to_degrees();
                assert!((view - last).abs() < 2.0, "{lift}, frame {i}: from {last} to {view}");
                assert!((view - lift).abs() < 11.0, "{lift}, frame {i}: {view}");
                last = view;
            }
        }
    }

    #[test]
    fn air_first_person_view_stays_with_a_spinning_bike() {
        let hold_s = RideControls {
            weight_shift: -1.0,
            ..default()
        };
        let step = 1.0 / 60.0;
        for dt in [0.007_f32, 0.016, 0.033] {
            let (mut app, _) = air_test_scene();
            let w = app.world_mut();
            console_reply(w, "launch 200 1100".into());
            w.flush();
            let (mut waiting, mut last, mut most) = (0.0_f32, 0.0_f32, 0.0_f32);
            for _ in 0..(1.6 / dt) as usize {
                waiting += dt;
                while waiting >= step {
                    step_air_scene(w, hold_s);
                    waiting -= step;
                }
                // What draw_between_steps leaves for this frame.
                let mut ride = w.resource_mut::<RideToggle>();
                ride.mounted.as_mut().unwrap().draw_alpha = Some(waiting / step);
                let (view, bike) = first_person_frame(w, dt);
                assert!(
                    bike - view <= FP_AIR_MAX_LAG + 1e-4,
                    "{dt}: view trails by {}",
                    (bike - view).to_degrees()
                );
                assert!(view >= last - 1e-5, "{dt}: view turned back");
                last = view;
                most = most.max(bike - view);
            }
            assert!(last > std::f32::consts::TAU, "{dt}: {}", last.to_degrees());
            assert!(
                most > FP_AIR_MAX_LAG - 0.02,
                "{dt}: the limit was never reached"
            );
        }
    }

    #[test]
    fn air_first_person_view_has_no_jump_at_takeoff_or_after_a_loop() {
        // Off a ramp with the nose up: no snap on the first frame, close within a second.
        let pitch = 25_f32.to_radians();
        let mut limit = 0.0;
        let mut view = follow_air_pitch(0.0, &mut limit, pitch, 0.016);
        assert!(view < 3_f32.to_radians(), "{}", view.to_degrees());
        for _ in 0..60 {
            view = follow_air_pitch(view, &mut limit, pitch, 0.016);
        }
        assert!(pitch - view < FP_AIR_MAX_LAG);
        // A view still counting a turn the bike has dropped does not sweep back through it.
        let mut limit = FP_AIR_MAX_LAG;
        let view = follow_air_pitch(365_f32.to_radians(), &mut limit, 10_f32.to_radians(), 0.016);
        assert!((view - 5_f32.to_radians()).abs() < 2_f32.to_radians());

        // A clean landing at 370: the drawn pitch and the view drop the whole turn together.
        let (mut app, _) = touch_down_at(370.0, RideControls::default());
        let w = app.world_mut();
        {
            let mut ride = w.resource_mut::<RideToggle>();
            let m = ride.mounted.as_mut().unwrap();
            for alpha in [0.0, 0.5, 1.0] {
                m.draw_alpha = Some(alpha);
                assert!(
                    (m.drawn_pitch() - m.suspension.pitch).abs() < 1_f32.to_radians(),
                    "{alpha}: drawn {}",
                    m.drawn_pitch().to_degrees()
                );
            }
            m.fp_air_pitch = 362_f32.to_radians();
        }
        let (view, _) = first_person_frame(w, 0.016);
        assert!(view.abs() < 3_f32.to_radians(), "{}", view.to_degrees());
    }

    #[test]
    fn wobble_request_does_not_cross_pilot_runs() {
        let (mut app, _) = air_test_scene();
        let world = app.world_mut();
        let mut ride = world.resource_mut::<RideToggle>();
        let limits = [100.0, 400.0];
        ride.set_wobble(limits);
        let w = &mut ride.mounted.as_mut().unwrap().wobble;
        w.hit(400.0, limits, true);
        w.step(0.0, 1.0, 900.0, false, 0.02);
        assert!(w.lean() > 0.0);
        crate::save::reset_ride_wobble(world);
        let ride = world.resource::<RideToggle>();
        assert_eq!(ride.wobble_limits, [0.0; 2]);
        assert_eq!(ride.mounted.as_ref().unwrap().wobble.lean(), 0.0);
    }

    #[test]
    fn landing_rebound_is_off_until_asked_and_grows_with_the_fall() {
        assert_eq!(RideToggle::default().landing_rebound, 0.0);
        assert_eq!(landing_bounce(0.0, 1500.0), 0.0);
        assert_eq!(landing_bounce(0.6, 300.0), 0.0);
        assert!((landing_bounce(0.6, 650.0) - 0.3).abs() < 1e-6);
        assert_eq!(landing_bounce(0.6, 1500.0), 0.6);
    }

    #[test]
    fn eased_lean_keeps_to_its_rates_at_any_frame_time() {
        let limits = LeanLimits {
            into: 100_f32.to_radians(),
            up: 122_f32.to_radians(),
            flick: 145_f32.to_radians(),
            accel: 1600_f32.to_radians(),
        };
        for dt in [0.007_f32, 0.016, 0.033] {
            let mut bank = Bank {
                limits,
                ..default()
            };
            // Far more steer than the lean can follow, one way and then the other.
            for (direct, most) in [(100.0_f32, limits.into), (-100.0, limits.flick)] {
                let want = BANK_LIMIT * direct.signum();
                for _ in 0..(1.5 / dt) as usize {
                    let before = bank.angle;
                    bank.steer_with_limit(direct, 1000.0, 686.0, BANK_LIMIT, dt * 1.5, dt);
                    let step = (bank.angle - before).abs();
                    assert!(step <= most * dt * 1.15, "{dt}: {}", (step / dt).to_degrees());
                }
                assert!((bank.angle - want).abs() < 1_f32.to_radians(), "{dt}: {}", bank.angle.to_degrees());
            }
            // Moved by something else, it starts again from there.
            (bank.angle, bank.velocity) = (0.1, 0.0);
            bank.steer_with_limit(-100.0, 1000.0, 686.0, BANK_LIMIT, dt * 1.5, dt);
            assert!(bank.angle > 0.0 && bank.angle <= 0.1, "{dt}: {}", bank.angle);
        }
    }

    #[test]
    fn a_landing_gives_once_down_and_back_then_the_rider() {
        assert_eq!(land_give(default(), 150.0), [[0.0; 2]; 2]);
        for dt in [0.007_f32, 0.016, 0.033] {
            let mut give = land_give(default(), 900.0);
            let (mut deepest, mut t) = ([0.0_f32; 2], 0.0);
            while t < 0.9 {
                give = give_step(give, dt);
                t += dt;
                for i in 0..2 {
                    assert!(give[i][0] >= 0.0, "{dt} {t}: up past level");
                    deepest[i] = deepest[i].max(give[i][0]);
                }
                if (0.1..0.2).contains(&t) {
                    assert!(give[1][0] > give[0][0] + 4.0, "{dt} {t}: then the rider comes down on them");
                }
            }
            for i in 0..2 {
                assert!(deepest[i] > 0.9 * GIVE[i][0] && deepest[i] <= GIVE[i][0] + 1e-3, "{dt}: {deepest:?}");
                assert!(give[i][0] < 0.2, "{dt}: still down {}", give[i][0]);
            }
        }
    }

    #[test]
    fn a_nose_still_up_falls_on_the_rear_wheel_and_the_forks_give() {
        let h = 1.0 / 240.0;
        let mut s = Suspension { pitch: 0.8, ..default() };
        let half = s.half_wheelbase_u();
        let mut z = 100.0;
        let rear = z - half * s.pitch.sin();
        s.land_nose(1000.0);
        let (mut lowest, mut ticks) = (0.0_f32, 0);
        while let Some(nod) = s.nod {
            s.nod_step(nod, &mut z, h);
            assert!((z - half * s.pitch.sin() - rear).abs() < 0.01, "the rear wheel stays put");
            lowest = lowest.min(s.pitch);
            ticks += 1;
            assert!(ticks < 480, "never settled: {}", s.pitch);
        }
        assert!((-NOSE_GIVE_MOST - 1e-4..-0.04).contains(&lowest), "{lowest}");
        assert_eq!(s.pitch, 0.0);
        // A level landing dips with its weight; a small hop does not.
        s.land_nose(1000.0);
        assert!(s.nod.is_some_and(|n| n.landed && n.rate < 0.0));
        s.land_nose(200.0);
        assert!(s.nod.is_none());
    }

    #[test]
    fn the_view_stays_with_the_bike_through_a_nose_up_landing() {
        for dt in [0.007_f32, 0.016, 0.033] {
            // Filmed: flown in at 45.9 degrees with the view on it, then level within about a sixth of a second.
            let nose = 45.9_f32.to_radians();
            let mut landing = Landing::after(nose, nose);
            let (mut t, mut last) = (0.0_f32, nose);
            while !landing.over() {
                // The first picture after touchdown still draws the bike as it flew.
                let bike = nose * (-(t / 0.06)).exp();
                t += dt;
                let view = landing.pitch(bike, dt);
                assert!((view - bike).abs() < 3_f32.to_radians(), "{dt} {t}: {}", (view - bike).to_degrees());
                assert!(view <= last + 1e-5, "{dt}: view turned back");
                last = view;
            }
            assert!(last.abs() < 0.1_f32.to_radians(), "{dt}: {}", last.to_degrees());
        }
        // A short hop whose view had barely left level: no nod up to meet the bike.
        let mut hop = Landing::after(3_f32.to_radians(), 10_f32.to_radians());
        for _ in 0..60 {
            assert!(hop.pitch(10_f32.to_radians(), 0.016) <= 3_f32.to_radians() + 1e-5);
        }
    }

    #[test]
    fn air_ordinary_hop_still_lands_level() {
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        console_reply(w, "launch 200 380".into());
        w.flush();
        let (mut flew, mut landed, mut pitch) = (false, false, 0.0_f32);
        for _ in 0..180 {
            step_air_scene(w, RideControls::default());
            let ride = w.resource::<RideToggle>();
            let m = ride
                .mounted
                .as_ref()
                .expect("an ordinary hop keeps the rider");
            if m.suspension.airborne() {
                flew = true;
            } else if flew {
                landed = true;
            }
            pitch = m.suspension.pitch;
        }
        assert!(flew && landed);
        assert!(pitch.abs() < 2_f32.to_radians(), "{}", pitch.to_degrees());
    }

    #[test]
    fn air_clean_landing_within_limits() {
        // Pure orientation checks: flat ground, post-360 flip, and matching a 15 deg slope.
        let flat_ok = evaluate_air_landing(
            0.0,
            20.0_f32.to_radians(),
            15.0_f32.to_radians(),
            Some(0.0),
            300.0,
            Vec3::Z,
        );
        assert!(flat_ok.clean && flat_ok.wheels_first, "{flat_ok:?}");

        let flipped_ok = evaluate_air_landing(
            0.0,
            (360.0 + 12.0_f32).to_radians(),
            -10.0_f32.to_radians(),
            Some(0.0),
            300.0,
            Vec3::Z,
        );
        assert!(flipped_ok.clean, "360 + 12 deg should land clean: {flipped_ok:?}");

        let slope = 15.0_f32.to_radians();
        let slope_normal = Vec3::new(-slope.sin(), 0.0, slope.cos()).normalize();
        let slope_ok = evaluate_air_landing(
            0.0,
            30.0_f32.to_radians(),
            0.0,
            Some(0.0),
            300.0,
            slope_normal,
        );
        assert!(
            slope_ok.clean && (slope_ok.pitch_err.to_degrees() - 15.0).abs() < 0.2,
            "landing within 15 deg of 15 deg slope should be clean: {slope_ok:?}"
        );

        // Full drive tick test: launch, do a slight pitch within limits, land cleanly.
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        console_reply(w, "launch 250 320".into());
        w.flush();

        let mut landed = false;
        let mut land_kick = 0.0_f32;
        let mut land_comp = [0.0; 2];
        for tick in 0..120 {
            let ctrl = if tick < 4 {
                RideControls {
                    weight_shift: -0.5,
                    ..default()
                }
            } else {
                RideControls::default()
            };
            step_air_scene(w, ctrl);
            let m = w
                .resource::<RideToggle>()
                .mounted
                .as_ref()
                .expect("clean landing within limits must stay mounted");
            if tick > 5 && !m.suspension.airborne() {
                landed = true;
                land_kick = m.motion.kick;
                land_comp = m.suspension.comp;
                break;
            }
        }
        assert!(landed, "bike should land on flat ground");
        assert!(land_kick > 0.0, "clean landing should apply impact camera kick");
        assert!(
            land_comp[0] > 0.0 || land_comp[1] > 0.0,
            "clean landing should compress suspension: {land_comp:?}"
        );
    }

    #[test]
    fn air_upside_down_and_bad_angle_landing_crashes() {
        // Upside-down by pitch or roll always crashes.
        let inverted_pitch = evaluate_air_landing(0.0, std::f32::consts::PI, 0.0, Some(0.0), 0.0, Vec3::Z);
        assert!(!inverted_pitch.clean && !inverted_pitch.wheels_first);

        let inverted_roll = evaluate_air_landing(0.0, 0.0, std::f32::consts::PI, Some(0.0), 0.0, Vec3::Z);
        assert!(!inverted_roll.clean && !inverted_roll.wheels_first);

        // Exceeding 40 deg pitch, 30 deg lean, or landing broadside at speed crashes.
        let steep_pitch = evaluate_air_landing(0.0, 45.0_f32.to_radians(), 0.0, Some(0.0), 200.0, Vec3::Z);
        assert!(!steep_pitch.clean);

        let steep_lean = evaluate_air_landing(0.0, 0.0, 34.0_f32.to_radians(), Some(0.0), 200.0, Vec3::Z);
        assert!(!steep_lean.clean);

        let sideways = evaluate_air_landing(FRAC_PI_2, 0.0, 0.0, Some(0.0), 250.0, Vec3::Z);
        assert!(!sideways.clean);

        // Full drive scene: launch, flip upside down, land -> crashes and dismounts.
        let (mut app, root) = air_test_scene();
        let w = app.world_mut();
        console_reply(w, "launch 200 380".into());
        w.flush();
        {
            let mut ride = w.resource_mut::<RideToggle>();
            let m = ride.mounted.as_mut().unwrap();
            m.suspension.pitch = std::f32::consts::PI;
            m.suspension.pitch_rate = 0.0;
        }
        let mut crashed = false;
        for _ in 0..120 {
            step_air_scene(w, RideControls::default());
            if w.resource::<RideToggle>().mounted.is_none() {
                crashed = true;
                break;
            }
        }
        assert!(crashed, "upside-down landing must crash and dismount");
        assert!(
            w.resource::<RideToggle>().downed.contains_key(&root),
            "crashed bike must enter downed state"
        );
    }

    #[test]
    fn air_controls_gyro_yaw_roll_camera_and_pose_ease() {
        // Throttle in air adds nose-up gyro; brake adds nose-down gyro; momentum carries.
        let mut s_gas = Suspension::default();
        let mut z_gas = 300.0;
        for _ in 0..20 {
            s_gas.step_with_pitch(
                &mut z_gas,
                [Some(0.0); 2],
                PitchInput {
                    gas: 1.0,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                0.0,
                1.0 / 60.0,
            );
        }
        assert!(
            s_gas.pitch_rate > 0.3 && s_gas.pitch > 0.0,
            "throttle in air should add nose-up gyro: rate={} pitch={}",
            s_gas.pitch_rate,
            s_gas.pitch
        );
        let rate_before_coast = s_gas.pitch_rate;
        for _ in 0..10 {
            s_gas.step_with_pitch(
                &mut z_gas,
                [Some(0.0); 2],
                PitchInput {
                    top_speed: MAX_SPEED,
                    ..default()
                },
                0.0,
                1.0 / 60.0,
            );
        }
        assert!(
            s_gas.pitch_rate > 0.2 * rate_before_coast && s_gas.pitch_rate < rate_before_coast,
            "with the stick released the spin carries briefly, then bleeds off: before={rate_before_coast} after={}",
            s_gas.pitch_rate
        );

        let mut s_brake = Suspension::default();
        let mut z_brake = 300.0;
        for _ in 0..20 {
            s_brake.step_with_pitch(
                &mut z_brake,
                [Some(0.0); 2],
                PitchInput {
                    brake: 1.0,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                0.0,
                1.0 / 60.0,
            );
        }
        assert!(
            s_brake.pitch_rate < -0.3 && s_brake.pitch < 0.0,
            "brake in air should add nose-down gyro: rate={} pitch={}",
            s_brake.pitch_rate,
            s_brake.pitch
        );

        // A/D applies smaller yaw/roll torque and carries momentum.
        let (mut yaw, mut yaw_rate, mut bank) = (0.0, 0.0, Bank::default());
        for _ in 0..30 {
            step_air_angles(&mut yaw, &mut yaw_rate, &mut bank, 1.0, 1.0 / 60.0);
        }
        assert!(yaw > 0.05 && bank.angle > 0.05, "steer in air should yaw & roll");
        assert!(
            yaw_rate < AIR_MAX_PITCH_RATE && bank.velocity < AIR_MAX_PITCH_RATE,
            "air yaw/roll rates should be smaller than pitch rate"
        );
        let prev_yaw = yaw;
        step_air_angles(&mut yaw, &mut yaw_rate, &mut bank, 0.0, 1.0 / 60.0);
        assert!(yaw > prev_yaw, "air yaw momentum must carry after releasing steer");

        // Throttle spins rear wheel in air, and rider pose tucks slightly via ease (no snapping).
        let (mut app, _) = air_test_scene();
        let w = app.world_mut();
        console_reply(w, "launch 0 500".into());
        w.flush();
        step_air_scene(
            w,
            RideControls {
                gas: 1.0,
                ..default()
            },
        );
        let first_tuck = w
            .resource::<RideToggle>()
            .mounted
            .as_ref()
            .unwrap()
            .pose
            .weight_shift;
        assert!(
            first_tuck < AIR_POSE_TUCK * 0.5,
            "air rider tuck should ease in without snapping: {first_tuck}"
        );
        for _ in 0..25 {
            step_air_scene(
                w,
                RideControls {
                    gas: 1.0,
                    ..default()
                },
            );
        }
        let m = w.resource::<RideToggle>().mounted.as_ref().unwrap();
        assert!(
            m.wheel_speed[1] > 100.0,
            "throttle in air must spin rear wheel: {}",
            m.wheel_speed[1]
        );
        assert!(
            m.pose.weight_shift > 0.3,
            "rider should tuck slightly in air: {}",
            m.pose.weight_shift
        );

        // Camera follows pitch smoothly in air and levels back on landing.
        let mut chase = Chase::default();
        let mut p_air = 0.0;
        for _ in 0..30 {
            p_air = chase.update_air_pitch(true, FRAC_PI_2, 1.0 / 60.0);
        }
        assert!(
            p_air > 15.0_f32.to_radians(),
            "camera pitch should follow bike pitch in air: {:.1} deg",
            p_air.to_degrees()
        );
        let mut p_land = p_air;
        for _ in 0..60 {
            p_land = chase.update_air_pitch(false, 0.0, 1.0 / 60.0);
        }
        assert!(
            p_land.abs() < 1.0_f32.to_radians(),
            "camera pitch should level back on landing: {:.1} deg",
            p_land.to_degrees()
        );
    }

    #[test]
    fn ground_ws_keeps_wheelie_and_stoppie_behaviour() {
        // Grounded: gas + S lifts wheelie, W lowers it; brake + W lifts stoppie.
        let mut s = Suspension {
            comp: SAG,
            ..default()
        };
        let mut z = 0.0;
        let dt = 1.0 / 60.0;
        for _ in 0..45 {
            s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    gas: 1.0,
                    weight_shift: -1.0,
                    speed: 200.0,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.0,
                dt,
            );
        }
        assert!(
            s.is_wheelie() && s.rel_pitch() > 10.0_f32.to_radians(),
            "S + gas on ground must lift wheelie: mode={:?} pitch={:.1}",
            s.pitch_mode,
            s.rel_pitch().to_degrees()
        );
        for _ in 0..45 {
            s.step_with_pitch(
                &mut z,
                [Some(0.0); 2],
                PitchInput {
                    gas: 0.2,
                    weight_shift: 1.0,
                    speed: 200.0,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.0,
                dt,
            );
        }
        assert_eq!(s.pitch_mode, PitchMode::Grounded, "W on ground must settle wheelie");

        let mut s2 = Suspension {
            comp: SAG,
            ..default()
        };
        let mut z2 = 0.0;
        for _ in 0..45 {
            s2.step_with_pitch(
                &mut z2,
                [Some(0.0); 2],
                PitchInput {
                    brake: 1.0,
                    weight_shift: 1.0,
                    speed: 350.0,
                    top_speed: MAX_SPEED,
                    ..default()
                },
                686.0,
                dt,
            );
        }
        assert!(
            s2.is_stoppie() && s2.rel_pitch() < -5.0_f32.to_radians(),
            "W + brake on ground must lift stoppie: mode={:?} pitch={:.1}",
            s2.pitch_mode,
            s2.rel_pitch().to_degrees()
        );
    }

    #[test]
    fn forward_stick_in_the_air_pitches_without_rolling() {
        assert_eq!(air_steer_from_stick(0.4, 0.9), 0.0);
        assert_eq!(air_steer_from_stick(-0.2, 0.0), 0.0);
        assert_eq!(air_steer_from_stick(0.8, 0.3), 0.8);
        assert_eq!(air_steer_from_stick(-1.0, 0.0), -1.0);
    }

}

#[cfg(test)]
#[test]
fn a_bike_model_may_name_how_far_beside_it_the_rider_gets_off() {
    assert_eq!(get_off_side(["rider", "get_off:1.0"].into_iter()), Some(70.0));
    assert_eq!(get_off_side(["rider", "peg_l"].into_iter()), None);
    assert_eq!(get_off_side(["get_off:near"].into_iter()), None);
    assert_eq!(get_off_side(["get_off:40"].into_iter()), None);
    assert!((GET_OFF_SIDE / 70.0 - 1.43).abs() < 0.01);
}
