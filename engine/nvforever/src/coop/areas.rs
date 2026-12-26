//! Co-op replication: players in one game in different places, far apart [design: step 1
//! and the AI half of step 2 of the multi-area plan].
//!
//! The host's game simulates each guest's surroundings as it does its own while the
//! guest is away from it:
//!
//! - **Scripts, OnLoad and packages**: the cells around each guest are in
//!   `Game::loaded_cells` with the host's (`Game::set_coop_cells`).
//! - **The AI's high process**: the residents there walk, take up their packages and
//!   fight every frame (`Streamer::coop_areas`, `residents::simulated`), on the navmesh:
//!   the host's physics covers its own cells only, so there is no collision there.
//! - **Drawing**: each guest draws its own surroundings (its own streamer), with the
//!   host's actors there where the host's AI has them (`Residents::simulated_undrawn`,
//!   sent on the actor stream as the drawn ones are, `share_npcs`).
//!
//! A guest near the edge of the host's drawn cells can see into undrawn cells.
//! Doors and fast travel move only the
//! one who uses them; a script moving the host's player takes everyone (`leash`).

use super::*;
use fnv_nav::Space;
use nvf_play::waits::{self, Spot};
use std::collections::BTreeSet;
use std::time::Duration;

/// Exterior cells searched each way from a guest's cell: three cells cover the actor
/// stream's [`super::replication::REACH`] (9000 units) even when the guest stands at the
/// edge of its cell, before filtering by exact cell distance.
const AROUND: i32 = 3;
/// How often the areas' cost is logged, seconds.
const LOG_EVERY: f32 = 10.0;

pub(crate) static DETECTION: Spot = Spot::new("detection");
pub(crate) static COMBAT: Spot = Spot::new("drawn combat");
pub(crate) static TAKE_CELLS: Spot = Spot::new("take cells");
pub(crate) static MOVEMENT: Spot = Spot::new("packages and walks");
pub(crate) static APART: Spot = Spot::new("separation");
pub(crate) static SOCIAL: Spot = Spot::new("AI social");
pub(super) static SEND: Spot = Spot::new("player state");
pub(super) static EVENTS: Spot = Spot::new("events");
pub(super) static DOORS: Spot = Spot::new("doors");
pub(super) static STAND_INS: Spot = Spot::new("stand-ins");
pub(super) static PUPPETS: Spot = Spot::new("puppets");
pub(super) static FACTS: Spot = Spot::new("NPC hostility and vitals");
pub(super) static STORY: Spot = Spot::new("story");
pub(super) static PROGRESS: Spot = Spot::new("progress");
pub(super) static FIELDS: Spot = Spot::new("stealth");
pub(super) static COLD: Spot = Spot::new("out cold");
pub(super) static REPLICATION: Spot = Spot::new("replication");
pub(super) static DIRTY_TICK: Spot = Spot::new("dirty ticks");
pub(super) static SWEEP_TICK: Spot = Spot::new("sweep ticks");
pub(super) static DIGEST: Spot = Spot::new("digests");
static AREAS: Spot = Spot::new("areas");

/// [design] As in frame_parts, read the existing clocks without resetting them.
/// These overlap (e.g. pathfinding inside AI, sweep ticks inside replication).
const PARTS: &[&Spot] = &[
    &AREAS, &waits::ACTORS, &TAKE_CELLS, &MOVEMENT, &APART, &SOCIAL,
    &waits::SCRIPTS, &waits::TRIGGERS, &waits::GAME_TICK,
    &DETECTION, &COMBAT, &waits::PHYSICS, &waits::AUDIO, &SEND, &EVENTS, &DOORS,
    &STAND_INS, &PUPPETS, &FACTS, &PROGRESS, &STORY, &FIELDS, &COLD, &REPLICATION, &DIRTY_TICK,
    &SWEEP_TICK, &DIGEST, &bevy::render::nvf_waits::PRESENT,
];

struct Reading {
    times: Vec<(&'static str, Duration)>,
    paths: u64,
    pairs: (u64, u64),
}

impl Reading {
    fn now(pairs: (u64, u64)) -> Self {
        use bevy::render::nvf_waits::{main_stage, MAIN};
        let main = MAIN.spent();
        let mut times = vec![
            ("update", main[main_stage::UPDATE as usize]),
            ("post update", main[main_stage::POST_UPDATE as usize]),
            ("render wait", main[main_stage::RENDER_WAIT as usize]),
            ("paths", fnv_nav::path::probe::time()),
        ];
        times.extend(PARTS.iter().map(|s| (s.name(), s.spent())));
        Self { times, paths: fnv_nav::path::probe::searches().0, pairs }
    }

    fn since(&self, before: &Self, frames: u32) -> String {
        let per = 1.0 / f64::from(frames.max(1));
        let parts: Vec<_> = self.times.iter().zip(&before.times).map(|((name, now), (_, was))| {
            let ms = now.saturating_sub(*was).as_secs_f64() * 1000.0 * per;
            format!("{name} {ms:.3}")
        }).collect();
        let paths = self.paths.saturating_sub(before.paths);
        let pairs = self.pairs.0.saturating_sub(before.pairs.0) as f64 * per;
        let skipped = self.pairs.1.saturating_sub(before.pairs.1) as f64 * per;
        format!("{} ms/frame (overlapping), {paths} path searches in window, {pairs:.0} trigger pairs/frame, {skipped:.0} box searches skipped/frame", parts.join(", "))
    }
}

/// The host's record of its guests' areas.
#[derive(Default)]
pub(super) struct Areas {
    /// Each guest away from the host: its place and centre cell (exterior grid).
    last: Vec<(u8, Place, (i32, i32))>,
    last_log: f32,
    frames: u32,
    frame_secs: f32,
    /// Seconds since the last cost line in the poses of the residents the AI moves, in the
    /// whole of `share_npcs` (those included) and in the far fights.
    pub(super) poses_secs: f64,
    pub(super) share_secs: f64,
    pub(super) far_secs: f64,
    /// `Residents::ai_seconds` at the last cost line.
    ai_secs: f64,
    before: Option<Reading>,
}

/// The host's side, each frame: the guests' surroundings join what it simulates.
#[allow(clippy::type_complexity)]
pub(super) fn coop_areas(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    mut streamer: ResMut<Streamer>,
    (mut script, residents, world, loc): (Option<ResMut<nvf_play::script::ScriptState>>, Option<Res<Residents>>, Option<Res<WorldData>>, Option<Res<Location>>),
    sim: Option<Res<nvf_play::sim::SimState>>,
    phys: Option<Res<nvf_play::phys::PhysState>>,
) {
    let coop = &mut *coop;
    let hosting = coop.link.as_ref().is_some_and(|l| l.is_host());
    let rt = script.as_deref_mut().and_then(|s| s.rt.as_mut());
    let (Some(rt), Some(world), Some(loc), true) = (rt, world, loc, hosting) else {
        coop.areas.before = None;
        if !streamer.coop_areas.is_empty() {
            streamer.coop_areas.clear();
        }
        return;
    };
    let game = &mut rt.game;
    let now = time.elapsed_secs();
    if coop.areas.before.is_none() {
        coop.areas = Areas {
            last: std::mem::take(&mut coop.areas.last),
            last_log: now,
            before: Some(Reading::now(rt.triggers.host_pairs)),
            ai_secs: residents.as_deref().map_or(0.0, |r| r.ai_seconds),
            ..Default::default()
        };
    }
    let timed = AREAS.enter();
    let here = place_of(&loc);
    let mut areas = Vec::new();
    let mut edges = Vec::new();
    let mut now_list = Vec::new();
    let mut cells = BTreeSet::new();
    for (&id, p) in coop.peers.iter().filter(|(_, p)| !p.lost) {
        let Some((_, s)) = p.samples.back() else { continue };
        let centre = fnv_world::cell_of(s.feet[0], s.feet[1]);
        match s.place {
            Place::Interior(c) => {
                if here == s.place {
                    continue;
                }
                areas.push(fnv_ai::LoadedArea { space: Space::Interior(c), cells: Default::default() });
                cells.insert(FormId(c));
            }
            Place::Exterior(w) => {
                let same_world = here == s.place && w == world.world && streamer.interior.is_none();
                // Even a guest standing in a drawn cell can see across its edge.
                let drawn = same_world && streamer.loaded.contains_key(&centre);
                let reach = if drawn { super::HIDE_REACH } else { super::replication::REACH };
                let around = guest_cells(s.feet, reach, same_world, |c| streamer.loaded.contains_key(c));
                if around.is_empty() {
                    continue;
                }
                let area = fnv_ai::LoadedArea { space: Space::World(w), cells: around };
                if drawn {
                    edges.push(area);
                    continue;
                }
                areas.push(area);
                if let Some(c) = game.world.placed.world_grid.get(&FormId(w)).and_then(|g| g.get(&centre)) {
                    cells.insert(*c);
                }
            }
        }
        now_list.push((id, s.place, centre));
    }
    if now_list != coop.areas.last {
        for (id, place, centre) in &now_list {
            if !coop.areas.last.iter().any(|(i, p, c)| i == id && p == place && c == centre) {
                info!("co-op areas: player {} is away from the host, in {}: its surroundings are simulated here", id + 1, place_name(&world, *place, *centre));
            }
        }
        for (id, ..) in coop.areas.last.iter().filter(|(i, ..)| !now_list.iter().any(|(j, ..)| j == i)) {
            info!("co-op areas: player {} is back in the host's area (or gone)", id + 1);
        }
        coop.areas.last = now_list;
    }
    append_edges(&mut areas, edges);
    if streamer.coop_areas != areas {
        streamer.coop_areas = areas;
    }
    game.set_coop_cells(cells);
    drop(timed);
    // The cost: frame time, the process's memory and each area's actors, now and then.
    let a = &mut coop.areas;
    a.frames += 1;
    a.frame_secs += time.delta_secs();
    if now - a.last_log >= LOG_EVERY {
        let undrawn = residents.as_deref().map(|r| r.simulated_undrawn(&world, &streamer)).unwrap_or_default();
        let per: Vec<String> = streamer
            .coop_areas
            .iter()
            .zip(&a.last)
            .map(|(area, (id, place, centre))| {
                let n = undrawn.iter().filter(|x| area.holds(x.2, x.3)).count();
                format!("player {} in {}: {n} actors simulated undrawn", id + 1, place_name(&world, *place, *centre))
            })
            .collect();
        info!(
            "co-op areas: {} away from the host; host frame avg {:.2} ms over {} frames; private memory {} MB; script cells {}{}{}",
            per.len(),
            1000.0 * a.frame_secs / a.frames.max(1) as f32,
            a.frames,
            private_mb().map_or("?".into(), |m| m.to_string()),
            game.loaded_cells.len(),
            if per.is_empty() { "" } else { "; " },
            per.join("; ")
        );
        // What of it these actors cost, for a before and after (#9598).
        let ms = |s: f64| 1000.0 * s / f64::from(a.frames.max(1));
        let ai = residents.as_deref().map_or(0.0, |r| r.ai_seconds);
        let reading = Reading::now(rt.triggers.host_pairs);
        let parts = reading.since(a.before.as_ref().expect("host window started"), a.frames);
        a.before = Some(reading);
        let cells: usize = streamer.coop_areas.iter().map(|area| area.cells.len().max(1)).sum();
        info!(
            "co-op cost: per frame: residents' AI {:.3} ms, their poses {:.3} ms, NPC states {:.3} ms (poses included), far fights {:.3} ms; {} actors simulated undrawn, {} guest slots, {cells} guest AI cells, {} residents, {} NPC states, {} NPC bodies, {} materialised refs; {parts}",
            ms((ai - a.ai_secs).max(0.0)),
            ms(a.poses_secs),
            ms(a.share_secs),
            ms(a.far_secs),
            undrawn.len(),
            coop.peers.len(),
            residents.as_deref().map_or(0, Residents::resident_count),
            coop.repl.host_npcs.len(),
            phys.as_deref().map_or(0, |p| p.npcs.len()),
            sim.as_deref().map_or(0, |s| s.world.changed().len())
        );
        (a.ai_secs, a.poses_secs, a.share_secs, a.far_secs) = (ai, 0.0, 0.0, 0.0);
        a.last_log = now;
        a.frames = 0;
        a.frame_secs = 0.0;
    }
}

/// [design] Filter the reach set in place. The host's grid matters only in its own world.
fn guest_cells(feet: [f32; 3], reach: f32, same_world: bool, drawn: impl Fn(&(i32, i32)) -> bool) -> BTreeSet<(i32, i32)> {
    let mut around = exterior_cells_within_reach(feet, reach);
    if same_world {
        around.retain(|c| !drawn(c));
    }
    around
}

// The log zips the away guests with the prefix of this list.
fn append_edges(areas: &mut Vec<fnv_ai::LoadedArea>, edges: Vec<fnv_ai::LoadedArea>) {
    areas.extend(edges);
}

/// Exterior grid cells around `feet` whose nearest horizontal point lies within `reach`
/// game units, always including the guest's own centre cell.
fn exterior_cells_within_reach(feet: [f32; 3], reach: f32) -> BTreeSet<(i32, i32)> {
    let centre = fnv_world::cell_of(feet[0], feet[1]);
    let mut cells = BTreeSet::new();
    cells.insert(centre);
    let r = reach.max(0.0);
    let reach_sq = r * r;
    for dx in -AROUND..=AROUND {
        for dy in -AROUND..=AROUND {
            let cx = centre.0 + dx;
            let cy = centre.1 + dy;
            let min_x = cx as f32 * fnv_world::CELL_SIZE;
            let min_y = cy as f32 * fnv_world::CELL_SIZE;
            let nx = feet[0].clamp(min_x, min_x + fnv_world::CELL_SIZE);
            let ny = feet[1].clamp(min_y, min_y + fnv_world::CELL_SIZE);
            let ddx = nx - feet[0];
            let ddy = ny - feet[1];
            if ddx * ddx + ddy * ddy <= reach_sq {
                cells.insert((cx, cy));
            }
        }
    }
    cells
}

fn place_name(world: &WorldData, place: Place, centre: (i32, i32)) -> String {
    match place {
        Place::Interior(c) => crate::nav::space_name(world, Space::Interior(c)),
        Place::Exterior(w) => format!("{} cell {:?}", crate::nav::space_name(world, Space::World(w)), centre),
    }
}

/// This process's private bytes, MB.
#[cfg(windows)]
pub(crate) fn private_mb() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a zeroed counters struct of the size given, filled by the call for this
    // process's own pseudo handle.
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb) };
    (ok != 0).then_some(c.PrivateUsage as u64 >> 20)
}

#[cfg(not(windows))]
pub(crate) fn private_mb() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_counts_only_the_window_and_amortises_intermittent_work() {
        let reading = |ms, paths, pairs| Reading { times: vec![("work", Duration::from_millis(ms))], paths, pairs };
        let before = reading(100, 99, (200, 70));
        let after = reading(105, 102, (280, 130));
        assert_eq!(after.since(&before, 4), "work 1.250 ms/frame (overlapping), 3 path searches in window, 20 trigger pairs/frame, 15 box searches skipped/frame");
    }

    #[test]
    fn guest_cells_match_filtering_the_full_reach_set() {
        let drawn = |c: &(i32, i32)| c.0 < -1;
        for feet in [[0.0; 3], [-1.0, 2048.0, 0.0], [-4097.0, -4097.0, 0.0]] {
            for same in [true, false] {
                let old: BTreeSet<_> = exterior_cells_within_reach(feet, replication::REACH).into_iter().filter(|c| !same || !drawn(c)).collect();
                assert_eq!(guest_cells(feet, replication::REACH, same, drawn), old);
            }
        }
    }

    #[test]
    fn an_edge_area_does_not_take_an_away_guests_count() {
        let edge = fnv_ai::LoadedArea { space: Space::World(8), cells: [(2, 3)].into() };
        let mut areas = vec![fnv_ai::LoadedArea { space: Space::Interior(9), cells: Default::default() }];
        append_edges(&mut areas, vec![edge]);
        assert_eq!(areas[0].space, Space::Interior(9));
        assert_eq!(areas[1].space, Space::World(8));
    }

    #[test]
    fn guest_at_cell_center_includes_only_25_cells_within_reach() {
        let half = fnv_world::CELL_SIZE * 0.5;
        let cells = exterior_cells_within_reach([half, half, 0.0], replication::REACH);
        assert_eq!(cells.len(), 25);
        assert!(cells.iter().all(|&(cx, cy)| cx.abs() <= 2 && cy.abs() <= 2), "no ring-3 cells: {cells:?}");
        for dx in -2..=2 {
            for dy in -2..=2 {
                assert!(cells.contains(&(dx, dy)), "missing ({dx}, {dy})");
            }
        }
    }

    #[test]
    fn guest_near_east_and_northeast_edge_includes_only_nearby_ring3_strip() {
        let s = fnv_world::CELL_SIZE;
        // Near East edge (vertically centred): East ring-3 middle strip only, not West/North/South ring-3 or far West corners.
        let east = exterior_cells_within_reach([s - 1.0, s * 0.5, 0.0], replication::REACH);
        assert!(east.len() < 49, "got {} cells", east.len());
        assert_eq!(east.len(), 26);
        assert!(east.contains(&(3, 0)));
        assert!(east.contains(&(3, 1)));
        assert!(east.contains(&(3, -1)));
        assert!(!east.contains(&(3, 2)));
        assert!(!east.contains(&(3, -2)));
        assert!(!east.contains(&(-3, 0)));
        assert!(!east.contains(&(0, 3)));
        assert!(!east.contains(&(0, -3)));
        assert!(!east.contains(&(-2, 2)));
        assert!(!east.contains(&(-2, -2)));

        // Near North-East corner: only the adjacent (3, 0..=1) and (0..=1, 3) ring-3 strips, not opposite sides or far corners.
        let ne = exterior_cells_within_reach([s - 1.0, s - 1.0, 0.0], replication::REACH);
        assert!(ne.len() < 49, "got {} cells", ne.len());
        assert_eq!(ne.len(), 24);
        assert!(ne.contains(&(3, 0)));
        assert!(ne.contains(&(3, 1)));
        assert!(ne.contains(&(0, 3)));
        assert!(ne.contains(&(1, 3)));
        assert!(!ne.contains(&(3, 3)));
        assert!(!ne.contains(&(3, 2)));
        assert!(!ne.contains(&(2, 3)));
        assert!(!ne.contains(&(3, -1)));
        assert!(!ne.contains(&(-1, 3)));
        assert!(!ne.contains(&(-3, 0)));
        assert!(!ne.contains(&(0, -3)));
        assert!(!ne.contains(&(-2, -2)));
        assert!(!ne.contains(&(-2, 2)));
        assert!(!ne.contains(&(2, -2)));
    }

    #[test]
    fn guest_centre_cell_is_always_included_at_zero_reach() {
        let cells = exterior_cells_within_reach([-70000.0, 2000.0, 100.0], 0.0);
        let centre = fnv_world::cell_of(-70000.0, 2000.0);
        assert_eq!(cells, BTreeSet::from([centre]));
    }
}
