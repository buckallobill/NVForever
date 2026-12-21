//! Segment clipping shared by in-place doors and moving collision bounds.

/// First fraction of the segment inside the local bounds, including the boundary.
pub fn entry<const N: usize>(p: [f32; N], q: [f32; N], lo: [f32; N], hi: [f32; N]) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..N {
        let d = q[k] - p[k];
        if d.abs() < 1e-6 {
            if p[k] < lo[k] || p[k] > hi[k] {
                return None;
            }
            continue;
        }
        let (mut ta, mut tb) = ((lo[k] - p[k]) / d, (hi[k] - p[k]) / d);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// A solid's upright oriented bounds in game units. The local y axis is perpendicular to x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footprint {
    pub center: [f32; 3],
    pub x: [f32; 2],
    pub half: [f32; 3],
}

impl Footprint {
    fn local(&self, p: [f32; 3]) -> [f32; 3] {
        let [u, v] = self.x;
        let [x, y, z] = std::array::from_fn(|i| p[i] - self.center[i]);
        [u * x + v * y, u * y - v * x, z]
    }

    /// Sweep feet against the box expanded by the actor. Allow an actor caught by a
    /// moving body to walk out through a nearest face, never across the body.
    pub fn blocking_entry(&self, from: [f32; 3], to: [f32; 3], radius: f32, height: f32) -> Option<f32> {
        let [x, y, z] = self.half;
        let reach = x + y + 2.0 * radius;
        if (0..2).any(|i| from[i].min(to[i]) > self.center[i] + reach || from[i].max(to[i]) < self.center[i] - reach) {
            return None;
        }
        let hi = [x + radius, y + radius, z + 4.0];
        let lo = [-hi[0], -hi[1], -z - height];
        let (a, b) = (self.local(from), self.local(to));
        let t = entry(a, b, lo, hi)?;
        if t == 0.0 {
            let gap = (a[0].abs() - hi[0]).max(a[1].abs() - hi[1]);
            if (0..2).any(|i| a[i].abs() - hi[i] >= gap - 0.01 && b[i].abs() > a[i].abs() && b[i] * a[i] >= 0.0) {
                return None;
            }
        }
        Some(t)
    }

    pub fn blocks(&self, from: [f32; 3], to: [f32; 3], radius: f32, height: f32) -> bool {
        self.blocking_entry(from, to, radius, height).is_some()
    }

    pub fn corners(&self, margin: f32) -> [[f32; 3]; 4] {
        let [u, v] = self.x;
        let (a, b) = (self.half[0] + margin, self.half[1] + margin);
        [[-a, -b], [a, -b], [a, b], [-a, b]].map(|[x, y]| {
            [self.center[0] + u * x - v * y, self.center[1] + v * x + u * y, self.center[2]]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oriented_sweep_misses_empty_aabb_corners_and_allows_escape() {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let o = Footprint { center: [0.0; 3], x: [s, s], half: [90.0, 10.0, 10.0] };
        let blocked = |a, b| o.blocks(a, b, 5.0, 100.0);
        assert!(!blocked([-60.0, 55.0, 0.0], [-50.0, 60.0, 0.0]));
        assert!(blocked([-100.0, 100.0, 0.0], [100.0, -100.0, 0.0]));
        let caught = [-5.0, 5.0, 0.0];
        assert!(!blocked(caught, [-30.0, 30.0, 0.0]));
        assert!(blocked(caught, [30.0, -30.0, 0.0]));
        assert!(!blocked([0.0, 0.0, -150.0], [0.0, 0.0, -120.0]));
    }
}
