//! The ground one kind of actor can walk on without a break, for telling at once that a
//! place is out of reach (#10300) [design].
//!
//! The walkable areas ([`NavGraph::area`]) are the same for every actor: they join over
//! water, steep ground, ground closed to large creatures and gaps too narrow for a body. So
//! two banks of a river can be one area to an actor that has no way over, and A* then
//! searches the whole bank before it says so. Where both banks are large the backwards
//! search ([`NavGraph::cannot_reach_from_behind`]) does not tell either.
//!
//! Once a search has run long, the ground round its two ends is spread over from both at
//! once, by what one kind of actor ([`Kind`]) can cross, until the two meet (there may be a
//! way) or one side ends ([`NavGraph::spread`]). The side that ended is an island, kept
//! until the ground changes. So the cost follows what lies round the two ends, not the size
//! of the world: labelling the whole space instead took about 0.2 s in the Capital
//! Wasteland, a hitch of its own, again after every change of a door or an obstacle, also
//! where a long way round exists [observed: `fnvtool nav path`, Tale of Two Wastelands,
//! 2026-12-29, #10300].

use crate::graph::{EdgeKind, NavGraph, Space, NONE};
use crate::path::{PathParams, TriSet};
use crate::record::tri_flags;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

/// The limits of a [`PathParams`] that close ground for good, whatever doors do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Kind {
    large: bool,
    water: bool,
    ledges: bool,
    /// Bits of the slope limit (degrees) and of the clearance.
    slope: Option<u32>,
    radius: u32,
}

impl Kind {
    fn of(p: &PathParams) -> Kind {
        Kind {
            large: p.large,
            water: p.water,
            ledges: p.ledges || p.safe_drop_max.is_some(),
            slope: p.max_slope_deg.map(f32::to_bits),
            radius: p.radius.to_bits(),
        }
    }
}

/// All the triangles one kind of actor can get to from any of them, and no other.
type Island = Arc<TriSet>;

/// The islands found since the ways last changed.
pub(crate) type Grounds = Mutex<HashMap<(Space, Kind), Vec<Island>>>;

/// Kept at once, at most: kinds of actor and space, and islands of each.
const KINDS_KEPT: usize = 16;
const ISLANDS_KEPT: usize = 16;
/// The most triangles looked at round the two ends together before it is left open whether
/// a way exists [design: a triangle here costs a fraction of one in A*].
const SPREAD_CAP: usize = 200_000;

impl NavGraph {
    /// Whether the ground around `goal` is provably apart from that around `start`, both in
    /// `space`, for an actor of `p`'s kind. `false` when a way may exist. Doors that open in
    /// place count as open and a drop as a way both ways, so it never denies a way there is.
    /// `work_out`: look at the ground if it is not known yet; else only what is known is
    /// asked.
    pub(crate) fn grounds_apart(&self, start: u32, goal: u32, space: Space, p: &PathParams, work_out: bool) -> bool {
        if p.through_closed || self.cross_space_edges.contains(&Some(space)) {
            return false;
        }
        // A closed start may be walked out of, and a closed goal is told by the search.
        let steep = p.max_slope_deg.map(|m| m.to_radians().cos() - 1e-4);
        if [start, goal].iter().any(|&t| self.space_of_tri(t) != Some(space) || !self.open_ground(t, p, steep)) {
            return false;
        }
        let apart = |to: u32| self.islands_apart(start, to, space, p, steep, work_out);
        if !apart(goal) {
            return false;
        }
        // An edge too narrow for the actor is crossed where it leads onto the goal itself.
        self.beside(goal).all(|n| !self.open_ground(n, p, steep) || apart(n))
    }

    /// Whether `a` and `b`, both open, are known to be on ground apart, or are found to be
    /// (`work_out`).
    fn islands_apart(&self, a: u32, b: u32, space: Space, p: &PathParams, steep: Option<f32>, work_out: bool) -> bool {
        let key = (space, Kind::of(p));
        let mut known = self.grounds.lock().unwrap_or_else(PoisonError::into_inner);
        for island in known.get(&key).into_iter().flatten() {
            match (island.contains(&a), island.contains(&b)) {
                (true, true) => return false,
                (false, false) => {}
                _ => return true,
            }
        }
        if !work_out {
            return false;
        }
        let (Some(island), _) = self.spread(a, b, p, steep) else { return false };
        if known.len() >= KINDS_KEPT && !known.contains_key(&key) {
            known.clear();
        }
        let islands = known.entry(key).or_default();
        if islands.len() >= ISLANDS_KEPT {
            islands.remove(0);
        }
        islands.push(Arc::new(island));
        true
    }

    /// The ground round `a` or round `b`, whichever ends first; `None` when the two meet, or
    /// together pass [`SPREAD_CAP`]. With it, how many triangles were seen.
    pub(crate) fn spread(&self, a: u32, b: u32, p: &PathParams, steep: Option<f32>) -> (Option<TriSet>, usize) {
        let _span = tracing::info_span!("nav::ground").entered();
        if a == b {
            return (None, 1);
        }
        let ledges = p.ledges || p.safe_drop_max.is_some();
        let mut seen = [TriSet::from_iter([a]), TriSet::from_iter([b])];
        let mut queues = [vec![a], vec![b]];
        let mut at = 0;
        loop {
            let looked = seen[0].len() + seen[1].len();
            if looked > SPREAD_CAP {
                return (None, looked);
            }
            for side in 0..2 {
                let Some(&t) = queues[side].get(at) else { return (Some(std::mem::take(&mut seen[side])), looked) };
                for n in self.beside(t) {
                    if seen[side].contains(&n) || !self.open_ground(n, p, steep) || !(self.joins(t, n, p.radius, ledges) || self.joins(n, t, p.radius, ledges)) {
                        continue;
                    }
                    if seen[1 - side].contains(&n) {
                        return (None, looked);
                    }
                    seen[side].insert(n);
                    queues[side].push(n);
                }
            }
            at += 1;
        }
    }

    /// The triangles with an edge to or from `t`.
    fn beside(&self, t: u32) -> impl Iterator<Item = u32> + '_ {
        let one_way = self.links_into.get(&t).map_or(&[][..], Vec::as_slice).iter().map(|&(n, _)| n);
        self.tris[t as usize].next.into_iter().filter(|&n| n != NONE).chain(one_way)
    }

    /// Whether an edge of `t` leads over to `n` for an actor of `radius`, doors aside.
    fn joins(&self, t: u32, n: u32, radius: f32, ledges: bool) -> bool {
        let tri = &self.tris[t as usize];
        (0..3).any(|e| {
            tri.next[e] == n
                && match tri.kind[e] {
                    EdgeKind::Internal | EdgeKind::Portal => true,
                    EdgeKind::LedgeDown | EdgeKind::LedgeUp => ledges,
                    EdgeKind::Boundary => false,
                }
                && !self.too_narrow(t, e, radius)
        })
    }

    /// Whether an actor of `p`'s kind may walk on `t`; `steep` is its slope limit as the
    /// least height of a triangle's normal.
    fn open_ground(&self, t: u32, p: &PathParams, steep: Option<f32>) -> bool {
        self.usable(t)
            && !(p.large && self.closed_to_large(t))
            && (p.water || !self.tris[t as usize].has(tri_flags::WATER))
            && steep.is_none_or(|s| self.up[t as usize] >= s)
    }

    /// Whether edge `e` of `t` is too narrow for an actor of `radius`: between two outline
    /// vertices and narrower than its clearance.
    pub(crate) fn too_narrow(&self, t: u32, e: usize, radius: f32) -> bool {
        let tri = &self.tris[t as usize];
        if !self.boundary_vertex[tri.v[e] as usize] || !self.boundary_vertex[tri.v[(e + 1) % 3] as usize] {
            return false;
        }
        let (l, r) = self.portal(t, e);
        (0..3).map(|k| (l[k] - r[k]).powi(2)).sum::<f32>().sqrt() < radius
    }

    /// What closes or opens ways has changed: the islands found no longer hold, and
    /// [`NavGraph::ways_stamp`] is a new one.
    pub(crate) fn ways_changed(&mut self) {
        self.grounds.get_mut().unwrap_or_else(PoisonError::into_inner).clear();
        self.ways_stamp = crate::obstacles::next_stamp();
    }

    /// A number no other state of a graph of this process had, new whenever something that
    /// can open or close a way changes: the ground (navmeshes switched, obstacles, runtime
    /// regions), a door's lock, its presence, its Minimal Use. While it stays, a search that
    /// found no way with the same [`PathParams`] finds none again.
    pub fn ways_stamp(&self) -> u64 {
        self.ways_stamp
    }
}
