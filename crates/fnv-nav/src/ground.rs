//! The ground one kind of actor can walk on without a break, for telling at once that a
//! place is out of reach (#10300) [design].
//!
//! The walkable areas ([`NavGraph::area`]) are the same for every actor: they join over
//! water, steep ground, ground closed to large creatures and gaps too narrow for a body. So
//! two banks of a river can be one area to an actor that has no way over, and A* then
//! searches the whole bank before it says so. Where both banks are large the backwards
//! search ([`NavGraph::cannot_reach_from_behind`]) does not tell either. [`Ground`] labels a
//! space's triangles by what one kind of actor ([`Kind`]) can cross, in one pass; it is
//! worked out only once a search has run long, and kept until the ground changes.

use crate::graph::{EdgeKind, NavGraph, Space, NONE};
use crate::path::PathParams;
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

/// One space's triangles by the ground they are part of, for one [`Kind`]: a label for each
/// triangle of `NavGraph::area_triangles`, in its order; [`NONE`] for closed ones.
#[derive(Debug)]
pub(crate) struct Ground(Vec<u32>);

/// The grounds worked out since the areas last changed.
pub(crate) type Grounds = Mutex<HashMap<(Space, Kind), Arc<Ground>>>;

/// Kept at once, at most: a label per triangle for each kind of actor and space.
const GROUNDS_KEPT: usize = 16;

fn root(of: &mut [u32], mut i: u32) -> u32 {
    while of[i as usize] != i {
        of[i as usize] = of[of[i as usize] as usize];
        i = of[i as usize];
    }
    i
}

impl NavGraph {
    /// Whether the ground around `goal` is provably apart from that around `start`, both in
    /// `space`, for an actor of `p`'s kind. `false` when a way may exist. Doors that open in
    /// place count as open and a drop as a way both ways, so it never denies a way there is.
    /// `work_out`: label the ground if it is not known yet (one pass over the space's
    /// triangles); else only what is known is asked.
    pub(crate) fn grounds_apart(&self, start: u32, goal: u32, space: Space, p: &PathParams, work_out: bool) -> bool {
        if p.through_closed || self.cross_space_edges.contains(&Some(space)) {
            return false;
        }
        let Some(tris) = self.area_triangles.get(&space) else { return false };
        let key = (space, Kind::of(p));
        let ground = {
            let mut known = self.grounds.lock().unwrap_or_else(PoisonError::into_inner);
            match known.get(&key) {
                Some(g) => g.clone(),
                None if !work_out => return false,
                None => {
                    if known.len() >= GROUNDS_KEPT {
                        known.clear();
                    }
                    let g = Arc::new(self.ground(tris, p));
                    known.insert(key, g.clone());
                    g
                }
            }
        };
        let label = |t: u32| tris.binary_search(&t).map_or(NONE, |i| ground.0[i]);
        let (from, to) = (label(start), label(goal));
        // A closed start may be walked out of, and a closed goal is told by the search.
        if from == NONE || to == NONE || from == to {
            return false;
        }
        // An edge too narrow for the actor is crossed where it leads onto the goal itself.
        let tri = &self.tris[goal as usize];
        let into = (0..3).map(|e| tri.next[e]).filter(|&n| n != NONE);
        let one_way = self.links_into.get(&goal).map_or(&[][..], Vec::as_slice).iter().map(|&(t, _)| t);
        !into.chain(one_way).any(|n| label(n) == from)
    }

    fn ground(&self, tris: &[u32], p: &PathParams) -> Ground {
        let _span = tracing::info_span!("nav::ground").entered();
        let steep = p.max_slope_deg.map(|m| m.to_radians().cos() - 1e-4);
        let open = |t: u32| {
            self.usable(t)
                && !(p.large && self.closed_to_large(t))
                && (p.water || !self.tris[t as usize].has(tri_flags::WATER))
                && steep.is_none_or(|s| self.up[t as usize] >= s)
        };
        let ledges = p.ledges || p.safe_drop_max.is_some();
        let mut of: Vec<u32> = tris.iter().zip(0u32..).map(|(&t, i)| if open(t) { i } else { NONE }).collect();
        for (i, &t) in tris.iter().enumerate() {
            if of[i] == NONE {
                continue;
            }
            let tri = &self.tris[t as usize];
            for e in 0..3 {
                let n = tri.next[e];
                let joins = n != NONE && match tri.kind[e] {
                    EdgeKind::Internal | EdgeKind::Portal => true,
                    EdgeKind::LedgeDown | EdgeKind::LedgeUp => ledges,
                    EdgeKind::Boundary => false,
                };
                if !joins || self.too_narrow(t, e, p.radius) {
                    continue;
                }
                let Ok(j) = tris.binary_search(&n) else { continue };
                if of[j] != NONE {
                    let (a, b) = (root(&mut of, i as u32), root(&mut of, j as u32));
                    of[a.max(b) as usize] = a.min(b);
                }
            }
        }
        for i in 0..of.len() {
            if of[i] != NONE {
                of[i] = root(&mut of, i as u32);
            }
        }
        Ground(of)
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

    /// What closes or opens ways has changed: the grounds worked out no longer hold, and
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
