//! Grounds one kind of actor can cross ([`crate::ground`], #10300) on synthetic navmeshes.

use super::{flat, graph, grid, seam, W};
use crate::graph::NavGraph;
use crate::path::{probe, PathError, PathParams, Place};
use crate::record::{link_kind, tri_flags};

/// Two banks of `n` by `n` squares, 100 units each, joined by a river four squares wide.
fn banks(n: usize) -> (NavGraph, Place, Place) {
    let width = n as f32 * 100.0;
    let mut a = grid(1, [0.0, 0.0], n, n, 100.0, &[], flat);
    let mut river = grid(2, [width, 0.0], 4, n, 100.0, &[], flat);
    let mut b = grid(3, [width + 400.0, 0.0], n, n, 100.0, &[], flat);
    river.triangles.iter_mut().for_each(|t| t.flags |= tri_flags::WATER);
    seam(&mut a, &mut river, link_kind::PORTAL);
    seam(&mut river, &mut b, link_kind::PORTAL);
    let y = n as f32 * 50.0 + 30.0;
    let from = Place { space: W, pos: [width - 440.0, y, 0.0] };
    let to = Place { space: W, pos: [width + 840.0, y, 0.0] };
    (graph(&[(a, W), (river, W), (b, W)]), from, to)
}

/// An actor that keeps out of the water searches the bank once, up to where the grounds are
/// worked out; every search after that is told at once, to whatever place over there.
#[test]
fn a_far_bank_out_of_reach_is_searched_for_once() {
    let (mut g, from, to) = banks(120);
    let dry = PathParams { water: false, ..PathParams::default() };
    assert!(g.can_reach(from, to, &dry), "by the walkable areas alone");
    let spent = |g: &NavGraph, to: Place, p: &PathParams| {
        let before = probe::on_this_thread();
        let found = g.find_path(from, to, p);
        let after = probe::on_this_thread();
        assert_eq!(after.0 - before.0, 1);
        (found, after.1 - before.1)
    };
    // The near bank alone has 28,800 triangles.
    let (found, first) = spent(&g, to, &dry);
    assert!(matches!(found, Err(PathError::Unreachable { .. })) && first <= 10_000, "{found:?}, {first}");
    let further = Place { space: W, pos: [to.pos[0] + 3_000.0, to.pos[1] - 2_000.0, 0.0] };
    assert_eq!(spent(&g, to, &dry), (Err(PathError::Unreachable { expanded: 0 }), 0));
    assert_eq!(spent(&g, further, &dry), (Err(PathError::Unreachable { expanded: 0 }), 0));
    // The river's near side, and an actor that swims, are found as before.
    assert!(spent(&g, Place { space: W, pos: [2_050.0, 2_030.0, 0.0] }, &dry).0.is_ok());
    assert!(spent(&g, to, &PathParams::default()).0.is_ok());
    // Another state of the ground is looked at anew.
    let stamp = g.ways_stamp();
    assert!(g.set_enabled(3, false) && g.set_enabled(3, true));
    assert_ne!(g.ways_stamp(), stamp);
    assert!(spent(&g, to, &dry).1 > 0);
}

/// Telling two places apart, or that they may be joined, looks at the ground round them, not
/// at the whole world: labelling all of it took 0.2 s in the Capital Wasteland, also where a
/// long way round was then found (#10300).
#[test]
fn only_the_ground_round_the_two_ends_is_looked_at() {
    // A bank of 100 squares by 100, a river, and 30 squares by 100 of dry
    // ground beyond it.
    let n = 100;
    let width = n as f32 * 100.0;
    let mut a = grid(1, [0.0, 0.0], n, n, 100.0, &[], flat);
    let mut river = grid(2, [width, 0.0], 4, n, 100.0, &[], flat);
    let mut b = grid(3, [width + 400.0, 0.0], 30, n, 100.0, &[], flat);
    river.triangles.iter_mut().for_each(|t| t.flags |= tri_flags::WATER);
    seam(&mut a, &mut river, link_kind::PORTAL);
    seam(&mut river, &mut b, link_kind::PORTAL);
    let g = graph(&[(a, W), (river, W), (b, W)]);
    let tri = |x: f32, y: f32| g.nearest(W, [x, y, 0.0], 100.0).expect("on the mesh").0;
    let (near, bank, beyond) = (tri(5_030.0, 5_030.0), tri(6_030.0, 5_030.0), tri(width + 1_430.0, 5_030.0));
    let all = g.tris.len();
    assert!(all > 26_000);
    let dry = PathParams { water: false, ..PathParams::default() };
    // The smaller side has 6,000 triangles: as many are looked at round the other end.
    let (island, looked) = g.spread(near, beyond, &dry, None);
    assert_eq!(island.map(|i| i.len()), Some(6_000));
    assert!(looked <= 13_000, "{looked} of {all}");
    // On one piece of ground the two meet long before it is all seen.
    let (island, looked) = g.spread(near, bank, &dry, None);
    assert!(island.is_none() && looked < 2_000, "{looked} of {all}");
    // What was found is known afterwards, from any place to any place across.
    assert!(!g.grounds_apart(near, beyond, W, &dry, false), "not looked at yet");
    assert!(g.grounds_apart(near, beyond, W, &dry, true));
    assert!(g.grounds_apart(tri(130.0, 130.0), tri(width + 630.0, 9_030.0), W, &dry, false));
    assert!(g.grounds_apart(beyond, near, W, &dry, false));
    assert!(!g.grounds_apart(near, bank, W, &dry, true));
}

/// What the grounds say against A* itself, on meshes with water, steep ground, ground
/// closed to large creatures and holes strewn over them: never apart where there is a way,
/// and apart wherever there is none (no doors and no ledges here).
#[test]
fn grounds_are_apart_just_where_no_way_leads() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut roll = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let (mut apart, mut joined) = (0, 0);
    for _ in 0..60 {
        let holes: Vec<(usize, usize)> = (0..12).map(|_| (roll(8) as usize, roll(8) as usize)).collect();
        let hills: Vec<f32> = (0..100).map(|_| if roll(6) == 0 { 90.0 } else { 0.0 }).collect();
        // Squares of 20 units: narrower than the wider actor's clearance.
        let mut m = grid(1, [0.0, 0.0], 8, 8, 20.0, &holes, |x, y| hills[(x / 20.0) as usize + 9 * (y / 20.0) as usize]);
        for t in &mut m.triangles {
            t.flags |= match roll(6) {
                0 => tri_flags::WATER,
                1 => tri_flags::NO_LARGE_CREATURES,
                _ => 0,
            };
        }
        let g = graph(&[(m, W)]);
        for p in [
            PathParams { radius: 10.0, water: false, ..PathParams::default() },
            PathParams { radius: 24.0, ..PathParams::default() },
            PathParams { radius: 10.0, large: true, max_slope_deg: Some(45.0), ..PathParams::default() },
        ] {
            for _ in 0..20 {
                let (a, b) = (roll(g.tris.len() as u64) as u32, roll(g.tris.len() as u64) as u32);
                let closed = |t: u32| {
                    let f = g.tris[t as usize];
                    !p.water && f.has(tri_flags::WATER) || p.large && f.has(tri_flags::NO_LARGE_CREATURES) || p.max_slope_deg.is_some() && g.up[t as usize] < 0.7
                };
                if closed(a) || closed(b) {
                    assert!(!g.grounds_apart(a, b, W, &p, true));
                    continue;
                }
                // The search as it was: nothing known beforehand.
                let fresh = PathParams { radius: p.radius + 1e-3, ..p.clone() };
                let way = g.leg_in_space(a, g.centre(a), b, g.centre(b), W, &fresh).is_some();
                assert_eq!(g.grounds_apart(a, b, W, &p, true), !way, "{a} to {b}, {p:?}");
                if way { joined += 1 } else { apart += 1 }
            }
        }
    }
    assert!(apart > 200 && joined > 200, "{apart} apart, {joined} joined");
}

/// What looking at the ground costs, by hand: `cargo test --release -p fnv-nav --lib --
/// --ignored --nocapture ground_timings`.
#[test]
#[ignore = "prints timings"]
fn ground_timings() {
    let (g, from, to) = banks(127);
    let dry = PathParams { water: false, ..PathParams::default() };
    for what in ["first", "second"] {
        let t = std::time::Instant::now();
        let found = g.find_path(from, to, &dry).map(|p| p.length);
        println!("{what} search over {} triangles: {:.2} ms, {found:?}", g.tris.len(), t.elapsed().as_secs_f64() * 1e3);
    }
    let (start, goal) = (g.nearest(W, from.pos, 100.0).unwrap().0, g.nearest(W, to.pos, 100.0).unwrap().0);
    let t = std::time::Instant::now();
    assert!(g.grounds_apart(start, goal, W, &PathParams { radius: 30.0, ..dry }, true));
    println!("the ground alone: {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
}
