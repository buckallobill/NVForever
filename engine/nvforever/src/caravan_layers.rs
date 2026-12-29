//! What lies on what in the Caravan pot, as drawn [design: the fork owner 2026-12-29, bills
//! never clip through each other].
//!
//! The solver's bodies (`caravan_pot`) press into each other a little: a note is pinned as it
//! lies, a hair tipped, and drawn bent and grown while it falls, so a corner of a lower note
//! came up through the one on it. The table is seen from straight above, where only the order
//! of the heights shows. So each frame every note is lifted, as drawn, until all of it lies
//! over the notes let go before it, and the caps and coins until they lie over the notes.

use bevy::prelude::{Quat, Vec2, Vec3};

/// The least a piece is drawn over what it lies on (table units).
pub const GAP: f32 = 0.5;
/// The corners a cap's or coin's face is measured with.
const ROUND_CORNERS: usize = 16;

/// A piece's surface as drawn: flat convex faces, and the box round them on the table.
#[derive(Debug, Clone, Default)]
pub struct Surface {
    faces: Vec<Vec<Vec3>>,
    lo: Vec2,
    hi: Vec2,
}

impl Surface {
    fn new(faces: Vec<Vec<Vec3>>) -> Surface {
        let points = || faces.iter().flatten().map(|p| p.truncate());
        let (lo, hi) = (points().fold(Vec2::MAX, Vec2::min), points().fold(Vec2::MIN, Vec2::max));
        Surface { faces, lo, hi }
    }

    /// A note with its middle at `at`, turned by `rot`, drawn `grow` times `size`; `profile`
    /// is its height at places along its length (-0.5 to 0.5), straight between them.
    pub fn note(at: Vec3, rot: Quat, grow: f32, size: Vec2, profile: &[(f32, f32)]) -> Surface {
        let p = |(x, z): (f32, f32), y: f32| at + rot * (Vec3::new(x * size.x, y * size.y, z) * grow);
        Surface::new(profile.windows(2).map(|w| vec![p(w[0], -0.5), p(w[1], -0.5), p(w[1], 0.5), p(w[0], 0.5)]).collect())
    }

    /// The lower face of a cap or coin `across` wide and `thick` tall.
    pub fn round(at: Vec3, rot: Quat, grow: f32, across: f32, thick: f32) -> Surface {
        // The corners stand round the circle, so the face covers all of it.
        let r = across / 2.0 / (std::f32::consts::PI / ROUND_CORNERS as f32).cos();
        let z = if (rot * Vec3::Z).z >= 0.0 { -thick / 2.0 } else { thick / 2.0 };
        let corner = |i: usize| {
            let a = Vec2::from_angle(i as f32 * std::f32::consts::TAU / ROUND_CORNERS as f32) * r;
            at + rot * (a.extend(z) * grow)
        };
        Surface::new(vec![(0..ROUND_CORNERS).map(corner).collect()])
    }

    fn lift(&mut self, by: f32) {
        for p in self.faces.iter_mut().flatten() {
            p.z += by;
        }
    }

    /// The most `under` comes up over this where the two overlap seen from above (negative:
    /// how far this is clear of it); `None` where they do not overlap.
    pub fn sunk_in(&self, under: &Surface) -> Option<f32> {
        if self.lo.cmpgt(under.hi).any() || under.lo.cmpgt(self.hi).any() {
            return None;
        }
        let mut most: Option<f32> = None;
        for a in &self.faces {
            for b in &under.faces {
                // Both are flat, so the difference is greatest at a corner of the overlap.
                for p in clip(a, b) {
                    let d = height(b, p.truncate()) - p.z;
                    most = Some(most.map_or(d, |m| m.max(d)));
                }
            }
        }
        most
    }
}

/// Twice the area of a face seen from above, its sign the way round its corners go.
fn turned(face: &[Vec3]) -> f32 {
    (0..face.len()).map(|i| face[i].truncate().perp_dot(face[(i + 1) % face.len()].truncate())).sum()
}

/// The part of `face` over or under `by`, seen from above, on `face`.
fn clip(face: &[Vec3], by: &[Vec3]) -> Vec<Vec3> {
    let way = turned(by).signum();
    let mut left = face.to_vec();
    for i in 0..by.len() {
        let (a, b) = (by[i].truncate(), by[(i + 1) % by.len()].truncate());
        let side = |p: Vec3| (b - a).perp_dot(p.truncate() - a) * way;
        let mut out = Vec::with_capacity(left.len() + 1);
        for k in 0..left.len() {
            let (p, q) = (left[k], left[(k + 1) % left.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp > 0.0 && sq < 0.0) || (sp < 0.0 && sq > 0.0) {
                out.push(p + (q - p) * (sp / (sp - sq)));
            }
        }
        left = out;
    }
    left
}

/// The height of a flat face at `at`; a face standing on its edge counts as its top.
fn height(face: &[Vec3], at: Vec2) -> f32 {
    let top = face.iter().fold(f32::MIN, |m, p| m.max(p.z));
    let n = (face[1] - face[0]).cross(face[2] - face[0]).normalize_or_zero();
    if n.z.abs() < 0.02 {
        return top;
    }
    let d = at - face[0].truncate();
    // Never over its own top: a corner of the overlap is only as exact as its numbers.
    (face[0].z - (n.x * d.x + n.y * d.y) / n.z).min(top)
}

/// How far to lift each note (in the order they were let go), and all the caps and coins,
/// so that nothing let go earlier shows through.
pub fn lifts(mut notes: Vec<Surface>, rounds: &[Surface]) -> (Vec<f32>, f32) {
    let mut by = vec![0.0f32; notes.len()];
    for k in 0..notes.len() {
        let need = notes[..k].iter().filter_map(|under| notes[k].sunk_in(under)).fold(f32::MIN, f32::max);
        by[k] = (need + GAP).max(0.0);
        notes[k].lift(by[k]);
    }
    // The caps and coins all go up by the same, so they lie on each other as they did.
    let need = rounds.iter().flat_map(|r| notes.iter().filter_map(|n| r.sunk_in(n))).fold(f32::MIN, f32::max);
    (by, (need + GAP).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(258.0, 145.0);
    const FLAT: [(f32, f32); 2] = [(-0.5, 0.0), (0.5, 0.0)];

    #[test]
    fn a_tipped_note_under_a_flat_one_does_not_come_through() {
        let low = Surface::note(Vec3::new(0.0, 0.0, 3.0), Quat::from_rotation_x(0.05), 1.0, SIZE, &FLAT);
        let top = Surface::note(Vec3::new(20.0, 10.0, 4.0), Quat::from_rotation_z(0.6), 1.0, SIZE, &FLAT);
        assert!(top.sunk_in(&low).unwrap() > 1.0, "the bodies clip");
        let (by, _) = lifts(vec![low.clone(), top.clone()], &[]);
        assert_eq!(by[0], 0.0);
        let mut top = top;
        top.lift(by[1]);
        assert!((top.sunk_in(&low).unwrap() + GAP).abs() < 1e-3);
    }

    #[test]
    fn a_note_beside_or_well_over_another_is_left_alone() {
        let low = Surface::note(Vec3::ZERO, Quat::IDENTITY, 1.0, SIZE, &FLAT);
        let beside = Surface::note(Vec3::new(300.0, 0.0, 0.0), Quat::IDENTITY, 1.0, SIZE, &FLAT);
        let over = Surface::note(Vec3::new(0.0, 0.0, 9.0), Quat::from_rotation_z(1.0), 1.0, SIZE, &FLAT);
        assert_eq!(beside.sunk_in(&low), None);
        assert!((over.sunk_in(&low).unwrap() + 9.0).abs() < 1e-4);
        assert_eq!(lifts(vec![low, beside, over], &[]).0, vec![0.0; 3]);
    }

    #[test]
    fn caps_go_over_the_lifted_notes_together() {
        let note = |z| Surface::note(Vec3::new(0.0, 0.0, z), Quat::IDENTITY, 1.0, SIZE, &FLAT);
        let cap = |x, z| Surface::round(Vec3::new(x, 0.0, z), Quat::IDENTITY, 1.0, 53.0, 10.0);
        let (by, round) = lifts(vec![note(1.0), note(1.0)], &[cap(0.0, 6.0), cap(400.0, 5.0)]);
        assert_eq!(by, vec![0.0, GAP]);
        assert!((round - 2.0 * GAP).abs() < 1e-4, "{round}");
    }
}
