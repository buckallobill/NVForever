//! Door openings as planes, and the rigid move a seamless door crossing gives the view, for
//! seamless doors (docs/design/seamless-doors.md, #5771).
//!
//! Everything here is NVForever's own design [design, #5771]: the original game shows a
//! loading screen at every load door, so nothing below describes its behaviour. Game
//! space, z up; headings are the game's compass headings (clockwise from +Y).

use crate::transform::{ref_rotation, Mat3};

/// The opening of a door: its bottom centre on the leaf's mid-plane, the horizontal unit
/// normal towards the door's front (the side its arrivals stand on), its half width and
/// height [design, #5771].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorFrame {
    pub origin: [f32; 3],
    pub n: [f32; 2],
    pub half_width: f32,
    pub height: f32,
}

/// Below this, the door's up axis leans too far for an upright opening (a hatch, a
/// trapdoor) [design, #5771].
pub const UPRIGHT_MIN: f32 = 0.98;

impl DoorFrame {
    /// The width axis in the plane: `n` turned a quarter turn counter-clockwise.
    pub fn u(&self) -> [f32; 2] {
        [-self.n[1], self.n[0]]
    }

    /// `p` in the frame: (along the width, along the front normal, above the bottom).
    pub fn local(&self, p: [f32; 3]) -> [f32; 3] {
        let d = [p[0] - self.origin[0], p[1] - self.origin[1]];
        let u = self.u();
        [u[0] * d[0] + u[1] * d[1], self.n[0] * d[0] + self.n[1] * d[1], p[2] - self.origin[2]]
    }

    /// The centre of the opening.
    pub fn centre(&self) -> [f32; 3] {
        [self.origin[0], self.origin[1], self.origin[2] + self.height * 0.5]
    }
}

/// A door's frame from its placement and its model's object bounds (OBND, model space,
/// min and max), with `front` a point on the door's front side (where arrivals stand).
/// The thin horizontal axis of the bounds is the leaf's normal; the other horizontal axis
/// is the width. `None` when the door is not upright ([`UPRIGHT_MIN`]) or its bounds are
/// not finite and positive [design, #5771].
pub fn door_frame(pos: [f32; 3], rot: [f32; 3], scale: f32, bounds: ([f32; 3], [f32; 3]), front: [f32; 3]) -> Option<DoorFrame> {
    let (min, max) = bounds;
    let ext = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    if !(scale.is_finite() && scale > 0.0) || ext.iter().any(|e| !(e.is_finite() && *e > 0.0)) {
        return None;
    }
    let r = ref_rotation(rot);
    if r[8] < UPRIGHT_MIN {
        return None;
    }
    let thin_x = ext[0] <= ext[1];
    let (thin_axis, width) = if thin_x { ([1.0, 0.0, 0.0], ext[1]) } else { ([0.0, 1.0, 0.0], ext[0]) };
    let local = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, min[2]];
    let origin = add(pos, mat(&r, local.map(|v| v * scale)));
    let ax = mat(&r, thin_axis);
    let len = (ax[0] * ax[0] + ax[1] * ax[1]).sqrt();
    if len < 1e-4 {
        return None;
    }
    let mut n = [ax[0] / len, ax[1] / len];
    if (front[0] - origin[0]) * n[0] + (front[1] - origin[1]) * n[1] < 0.0 {
        n = [-n[0], -n[1]];
    }
    Some(DoorFrame { origin, n, half_width: scale * width * 0.5, height: scale * ext[2] })
}

fn mat(m: &Mat3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
        m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
        m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
    ]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// A rigid move from one place's coordinates into another's: turned `yaw` about +z around
/// `from`, then put at `to`. A seamless crossing carries the view with it, from where the
/// player stood to where they arrive [design, #5771].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairTransform {
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// Counter-clockwise turn about +z (radians); it lowers a compass heading by as much.
    pub yaw: f32,
}

impl PairTransform {
    /// A direction (or velocity): turned only.
    pub fn dir(&self, v: [f32; 3]) -> [f32; 3] {
        let (s, c) = self.yaw.sin_cos();
        [c * v[0] - s * v[1], s * v[0] + c * v[1], v[2]]
    }

    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let d = self.dir([p[0] - self.from[0], p[1] - self.from[1], 0.0]);
        [self.to[0] + d[0], self.to[1] + d[1], p[2] - self.from[2] + self.to[2]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    const HOME: ([f32; 3], [f32; 3]) = ([-7.1, -45.3, -71.6], [2.8, 45.3, 71.6]);

    #[test]
    fn a_point_in_front_of_the_opening_is_along_its_normal() {
        let (h, o) = (0.7f32, [100.0, -40.0, 12.0]);
        let f = DoorFrame { origin: o, n: [h.sin(), h.cos()], half_width: 45.0, height: 140.0 };
        assert!(close(f.local([o[0] + 50.0 * h.sin(), o[1] + 50.0 * h.cos(), 12.0]), [0.0, 50.0, 0.0]));
        // The width axis is the normal turned a quarter turn counter-clockwise.
        let u = f.u();
        assert!(close(f.local([o[0] + 30.0 * u[0], o[1] + 30.0 * u[1], 40.0]), [30.0, 0.0, 28.0]));
        assert!(close(f.centre(), [100.0, -40.0, 82.0]));
    }

    /// The camera's carry at a crossing: the point the player stood on lands where they
    /// arrive, everything else turned about it, heights shifted alike.
    #[test]
    fn a_cut_turns_about_where_the_player_stood_and_puts_it_where_they_arrive() {
        let cut = PairTransform { from: [100.0, 200.0, 10.0], to: [-5000.0, 300.0, -40.0], yaw: FRAC_PI_2 };
        assert!(close(cut.point(cut.from), cut.to));
        assert!(close(cut.point([110.0, 200.0, 60.0]), [-5000.0, 310.0, 10.0]), "east of it turns to north of it");
        assert!(close(cut.dir([1.0, 0.0, 0.5]), [0.0, 1.0, 0.5]));
        let half = PairTransform { yaw: PI, ..cut };
        assert!(close(half.dir([0.0, 1.0, 0.0]), [0.0, -1.0, 0.0]));
    }

    #[test]
    fn frame_from_bounds() {
        // Goodsprings house door, placed facing +Y turned by 0.5, front at +X side.
        let f = door_frame([100.0, 200.0, 50.0], [0.0, 0.0, 0.5], 1.0, HOME, [100.0 + 300.0 * 0.5f32.cos(), 200.0 - 300.0 * 0.5f32.sin(), 0.0]).unwrap();
        assert!((f.half_width - 45.3).abs() < 1e-3 && (f.height - 143.2).abs() < 1e-3);
        assert!((f.origin[2] - (50.0 - 71.6)).abs() < 1e-3);
        // The normal is the model's local x axis turned, pointing at the front.
        assert!((f.n[0] - 0.5f32.cos()).abs() < 1e-4 && (f.n[1] + 0.5f32.sin()).abs() < 1e-4, "{:?}", f.n);
        // A hatch (rotated a quarter turn about x) has no frame.
        assert!(door_frame([0.0; 3], [FRAC_PI_2, 0.0, 0.0], 1.0, HOME, [100.0, 0.0, 0.0]).is_none());
        // Empty bounds have none.
        assert!(door_frame([0.0; 3], [0.0; 3], 1.0, ([0.0; 3], [0.0, 1.0, 1.0]), [1.0, 0.0, 0.0]).is_none());
    }
}
