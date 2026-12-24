//! The box round a mod rig: what shots, V.A.T.S. and walking bodies meet, and what
//! decides a mounted rig's use range and the room it needs.

use bevy::prelude::*;

/// A model's extent at rest at scale one, as `(low, high)` in the rig's own axes turned
/// to game axes (the model's up is +Z).
pub type RigBounds = (Vec3, Vec3);

/// The box for a model that has no extent of its own.
const FALLBACK: RigBounds = (Vec3::new(-24., -24., 0.), Vec3::new(24., 24., 128.));
/// Scale limits for [`FALLBACK`], so a large rig scale cannot make a wall of it.
const FALLBACK_SCALE: (f32, f32) = (0.25, 4.);

/// An upright box turned with the rig: `center` is from the rig's position, in the turned
/// frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigBox {
    pub yaw: f32,
    pub center: Vec3,
    pub half: Vec3,
}

fn rotation(rot: [f32; 4]) -> Quat {
    let q = Quat::from_array(rot);
    if q.is_finite() && q.length_squared() > 1e-6 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// The turn about +Z in a rig's rotation, in radians.
pub fn yaw(rot: [f32; 4]) -> f32 {
    let q = rotation(rot);
    if q.z * q.z + q.w * q.w > 1e-6 {
        2. * q.z.atan2(q.w)
    } else {
        0.
    }
}

/// The box round a rig of `scale` turned by `rot`. A tilt (a slope, a lean, a model that
/// needs standing up) widens the box; the box itself stays upright.
pub fn rig_box(rot: [f32; 4], scale: f32, bounds: Option<RigBounds>) -> RigBox {
    let yaw = yaw(rot);
    let scale = if scale.is_finite() { scale.abs() } else { 1. };
    let usable = bounds.filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo.cmple(*hi).all());
    let (lo, hi, scale, tilt) = match usable {
        Some((lo, hi)) => (
            lo,
            hi,
            scale.max(1e-3),
            Quat::from_rotation_z(-yaw) * rotation(rot),
        ),
        None => (
            FALLBACK.0,
            FALLBACK.1,
            scale.clamp(FALLBACK_SCALE.0, FALLBACK_SCALE.1),
            Quat::IDENTITY,
        ),
    };
    let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
    for corner in 0..8u32 {
        let pick = |bit: u32, lo: f32, hi: f32| if corner & bit == 0 { lo } else { hi };
        let p = tilt
            * (Vec3::new(
                pick(1, lo.x, hi.x),
                pick(2, lo.y, hi.y),
                pick(4, lo.z, hi.z),
            ) * scale);
        min = min.min(p);
        max = max.max(p);
    }
    RigBox {
        yaw,
        center: (min + max) * 0.5,
        half: ((max - min) * 0.5).max(Vec3::ONE),
    }
}

impl RigBox {
    /// Half extents of the smallest box centred on the rig's position, standing on it,
    /// that holds this one: what mounting reads.
    pub fn footing(&self) -> Vec3 {
        Vec3::new(
            self.center.x.abs() + self.half.x,
            self.center.y.abs() + self.half.y,
            (self.center.z + self.half.z).max(2.) * 0.5,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A horse: 0.76 m wide, 2.46 m long, its feet half a metre under its origin.
    const HORSE: RigBounds = (Vec3::new(-0.38, -1.3, -0.52), Vec3::new(0.38, 1.16, 1.94));

    fn near(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-3, "{a:?} != {b:?}");
    }

    #[test]
    fn the_box_is_the_models_own_size_times_the_scale() {
        let one = rig_box([0., 0., 0., 1.], 1., Some(HORSE));
        near(one.half, Vec3::new(1., 1.23, 1.23));
        near(one.center, Vec3::new(0., -0.07, 0.71));
        let big = rig_box([0., 0., 0., 1.], 70., Some(HORSE));
        near(big.half, Vec3::new(26.6, 86.1, 86.1));
        near(big.center, Vec3::new(0., -4.9, 49.7));
        near(big.footing(), Vec3::new(26.6, 91., 67.9));
    }

    #[test]
    fn a_model_without_an_extent_gets_the_old_size_with_a_limit() {
        for bounds in [
            None,
            Some((Vec3::splat(f32::NAN), Vec3::ONE)),
            Some((Vec3::ONE, Vec3::ZERO)),
        ] {
            let one = rig_box([0., 0., 0., 1.], 1., bounds);
            near(one.half, Vec3::new(24., 24., 64.));
            near(one.center, Vec3::new(0., 0., 64.));
            let big = rig_box([0., 0., 0., 1.], 70., bounds);
            near(big.half, Vec3::new(96., 96., 256.));
        }
    }

    #[test]
    fn the_box_turns_with_the_rig_and_a_tilt_only_widens_it() {
        let turned = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let b = rig_box(turned.to_array(), 70., Some(HORSE));
        assert!((b.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        near(b.half, Vec3::new(26.6, 86.1, 86.1));
        let leaning = turned * Quat::from_rotation_x(0.2);
        let l = rig_box(leaning.to_array(), 70., Some(HORSE));
        assert!((l.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{l:?}");
        assert!(l.half.y > b.half.y && l.half.z > b.half.z, "{l:?}");
        assert!((l.half.x - b.half.x).abs() < 1e-3);
    }
}
