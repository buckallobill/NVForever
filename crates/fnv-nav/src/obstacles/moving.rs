//! Moving obstacles use the same path, clearance and door handling as placed
//! objects. A funnel can cross a whole body without crossing a triangle edge.
//! Try the visible corners before adding door stops and indexing ledge links.

use crate::{NavGraph, PathParams, Space};
use fnv_world::footprint::Footprint;

type Point = [f32; 3];

impl NavGraph {
    /// The physics world owns the pose threshold and the lifetime of these bounds.
    pub fn sync_moving_obstacles(&mut self, bodies: impl IntoIterator<Item = (Space, Footprint)>) {
        let mut count = 0;
        for body in bodies {
            if let Some(old) = self.moving_obstacles.get_mut(count) {
                if *old != body {
                    *old = body;
                }
            } else {
                self.moving_obstacles.push(body);
            }
            count += 1;
        }
        self.moving_obstacles.truncate(count);
    }

    pub fn body_between(&self, space: Space, a: Point, b: Point, radius: f32) -> Option<Footprint> {
        // Leave room for the controller skin and the physics pose threshold.
        self.moving_obstacles.iter()
            .filter(|(s, _)| *s == space)
            .filter_map(|(_, o)| o.blocking_entry(a, b, radius.max(22.0) + 5.0, 129.0).map(|t| (t, *o)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, o)| o)
    }

    pub(crate) fn around_bodies(&self, space: Space, mut points: Vec<Point>, p: &PathParams) -> Vec<Point> {
        if self.moving_obstacles.is_empty() {
            return points;
        }
        let mut i = 1;
        // A long straight stretch may meet several parked bodies. Resolve the
        // nearest first and reconsider the remaining stretch, with a bounded
        // number of insertions even for overlapping or tightly packed bodies.
        let mut left = self.moving_obstacles.len().min(16);
        while i < points.len() && left > 0 {
            let (a, b) = (points[i - 1], points[i]);
            i += 1;
            let Some(o) = self.body_between(space, a, b, p.radius) else { continue };
            let Some(start) = self.locate(space, a, crate::path::LEVEL_GAP) else { continue };
            let mut best = None;
            let mut shortest = f32::INFINITY;
            // A corner can count as reached 16 units early. Keep that much
            // additional clearance so the next segment still misses the box.
            let corners = o.corners(p.radius.max(22.0) + 26.0);
            for (j, first) in corners.iter().enumerate() {
                for k in [j, (j + 1) % 4, (j + 3) % 4] {
                    let mut via = [*first, corners[k]];
                    let n = if j == k { 1 } else { 2 };
                    let (mut at, mut tri, mut length) = (a, start, 0.0);
                    let mut end = b;
                    let clear = via[..n].iter_mut().chain(std::iter::once(&mut end)).enumerate().all(|(index, next)| {
                        let goal = index == n;
                        let Some(t) = self.trace_line(space, tri, at, *next, p.radius * 0.75, p) else { return false };
                        let z = self.height_on(t, next[0], next[1]);
                        if goal && (z - b[2]).abs() > crate::path::LEVEL_GAP {
                            return false;
                        }
                        next[2] = z;
                        if goal {
                            if o.blocks(at, *next, p.radius.max(22.0) + 5.0, 129.0) {
                                return false;
                            }
                        } else if self.body_between(space, at, *next, p.radius).is_some() {
                            return false;
                        }
                        length += (next[0] - at[0]).hypot(next[1] - at[1]);
                        (at, tri) = (*next, t);
                        true
                    });
                    if clear && length < shortest {
                        shortest = length;
                        best = Some((via, n));
                    }
                }
            }
            if let Some((via, n)) = best {
                points.splice(i - 1..i - 1, via.into_iter().take(n));
                i += n - 1;
                left -= 1;
            }
        }
        points
    }
}
