//! Ways a fighter looked for and did not find, kept so that it does not search for them
//! again while nothing that decides the answer has changed (#10300) [design].
//!
//! A search that fails is the dear kind: it goes through all the ground on the fighter's
//! side, or to its limit. In a fight across a river every fighter asks again and again, from
//! the chase, the look every 2 s for a way after all, and the posts to flank or take cover
//! at (docs/design/combat-ai.md §24): the same answer each time, for as long as both sides
//! stand where they are.

use fnv_sim::FormId;
use fnv_nav::{NavGraph, PathError, PathParams, Place};
use std::collections::{BTreeMap, VecDeque};

/// A fight's search for a way to its target gives up after this many triangles for a leg
/// ([`PathParams::max_expanded`]), not after the 400,000 of a journey [design: long ways
/// found in the battle scenes took 4,000 to 6,000 (`fnv_nav`'s `REVERSE_CHECK_AFTER`), and a
/// search to 400,000 took 80 to 90 ms on a fast machine (#2870)].
pub const FIGHT_SEARCH_LIMIT: usize = 50_000;
/// The same for a combat post, which is never far off (`alert::post_route_allowed`) [design].
pub const POST_SEARCH_LIMIT: usize = 20_000;

/// A search that failed after fewer triangles than this is not kept: asking again costs next
/// to nothing, and the answer may change at the next step (a fighter in the air over the
/// navmesh, or on a crate) [design].
pub const DEAR: usize = 1_000;
/// Ends within this of the ones searched between are the same ends, game units [design:
/// a target or a fighter stepping about on the spot].
pub const SAME_ENDS: f32 = 128.0;
/// A way not found is looked for again after this long whatever stayed the same, seconds
/// [design: `alert::NO_WAY_RETRY_MAX`; an end moved by less than [`SAME_ENDS`] may have come
/// onto other ground].
pub const LOST_WAY_SECONDS: f64 = 16.0;
/// Kept for each fighter: its target, those it could turn to, its last posts [design].
const KEPT: usize = 12;

/// One search that found no way.
struct Lost {
    at: f64,
    from: Place,
    to: Place,
    /// What it was allowed ([`deciding`]).
    params: PathParams,
    /// [`NavGraph::ways_stamp`] of the graph searched.
    stamp: u64,
}

/// The ways each fighter did not find.
#[derive(Default)]
pub(crate) struct LostWays(BTreeMap<FormId, VecDeque<Lost>>);

impl LostWays {
    /// Whether `actor` looked for a way from about `from` to about `to` a short while ago,
    /// with the same `params` over the same ground, and found none.
    pub(crate) fn knows(&self, nav: &NavGraph, actor: FormId, from: Place, to: Place, params: &PathParams, now: f64) -> bool {
        let Some(lost) = self.0.get(&actor) else { return false };
        let mut decides = None;
        lost.iter().any(|l| {
            l.stamp == nav.ways_stamp()
                // A clock set back (a load) forgets too.
                && (0.0..LOST_WAY_SECONDS).contains(&(now - l.at))
                && near(l.from, from)
                && near(l.to, to)
                && l.params == *decides.get_or_insert_with(|| deciding(nav, params))
        })
    }

    /// `actor` looked for that way now and found none, for `why`: kept if it was [`DEAR`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add(&mut self, nav: &NavGraph, actor: FormId, from: Place, to: Place, params: &PathParams, why: &PathError, now: f64) {
        if !matches!(why, PathError::Unreachable { expanded } | PathError::TooFar { expanded } if *expanded >= DEAR) {
            return;
        }
        let lost = self.0.entry(actor).or_default();
        lost.retain(|l| (0.0..LOST_WAY_SECONDS).contains(&(now - l.at)) && l.stamp == nav.ways_stamp());
        if lost.len() >= KEPT {
            lost.pop_front();
        }
        lost.push_back(Lost { at: now, from, to, params: deciding(nav, params), stamp: nav.ways_stamp() });
    }

    /// `actor` is out of its fight.
    pub(crate) fn forget(&mut self, actor: FormId) {
        self.0.remove(&actor);
    }
}

fn near(a: Place, b: Place) -> bool {
    a.space == b.space && crate::goal::dist(a.pos, b.pos) < SAME_ENDS
}

/// `params` without what only makes ground dearer, or names a key or an open door that the
/// graph has no use for: a door opened elsewhere in the world, or a round taken from the
/// pack, does not have every fighter search again.
fn deciding(nav: &NavGraph, params: &PathParams) -> PathParams {
    let sorted = |mut v: Vec<u32>| {
        v.sort_unstable();
        v.dedup();
        v
    };
    PathParams {
        avoid: Vec::new(),
        avoid_cost: 1.0,
        keys: sorted(params.keys.iter().copied().filter(|k| nav.door_locks.values().any(|l| l.key == Some(*k))).collect()),
        open_doors: sorted(params.open_doors.iter().copied().filter(|d| nav.in_place.contains_key(d)).collect()),
        owned_doors: sorted(params.owned_doors.clone()),
        refused_doors: sorted(params.refused_doors.clone()),
        fallback: params.fallback.as_ref().map(|f| Box::new(deciding(nav, f))),
        ..*params
    }
}

/// `params` with its searches, the fallback's too, ending after `triangles` a leg.
pub(crate) fn within(mut params: PathParams, triangles: usize) -> PathParams {
    params.max_expanded = params.max_expanded.min(triangles);
    params.fallback = params.fallback.map(|f| Box::new(within(*f, triangles)));
    params
}
