//! What a long way round goes round (#9535, `crate::detour`) on synthetic navmeshes.

use super::{flat, graph, grid, W};
use crate::detour::is_detour;
use crate::graph::NavGraph;
use crate::obstacles::Obstacle;
use crate::path::{PathParams, Place};
use crate::record::tri_flags;

const BLOCK: u32 = 0x5B0;

/// Two long strips side by side, joined at the near end (the direct way) and 11,000 units
/// off at the far end, with an obstacle that comes and goes on the near join.
fn two_joins() -> (NavGraph, Place, Place) {
    let wall: Vec<(usize, usize)> = (1..11).map(|j| (1, j)).collect();
    let mut g = graph(&[(grid(1, [0.0, 0.0], 3, 12, 1000.0, &wall, flat), W)]);
    let block = Obstacle { reference: BLOCK, space: W, position: [1500.0, 500.0, 0.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0, bounds: ([-300.0, -300.0, 0.0], [300.0, 300.0, 90.0]), initially_enabled: false };
    g.set_obstacles(vec![block], |o| o.initially_enabled);
    (g, Place { space: W, pos: [500.0, 500.0, 0.0] }, Place { space: W, pos: [2500.0, 500.0, 0.0] })
}

#[test]
fn the_obstacle_a_long_way_round_goes_round_is_named() {
    let (mut g, from, to) = two_joins();
    let p = PathParams::default();
    let short = g.find_path(from, to, &p).unwrap();
    assert!(!is_detour(&short, from, to), "{}", short.length);
    g.sync_obstacles([(BLOCK, true)]);
    let long = g.find_path(from, to, &p).unwrap();
    assert!(long.length > 15_000.0 && is_detour(&long, from, to), "{}", long.length);
    let d = g.direct_way(from, to, &p).unwrap();
    assert_eq!(d.obstacles, [BLOCK]);
    assert!((d.length - 2000.0).abs() < 50.0, "{}", d.length);
    assert_eq!((d.doors.len(), d.navmeshes.len(), d.large, d.water, d.steep, d.narrow, d.avoided), (0, 0, 0, 0, 0, 0, 0));
    // Asking changes nothing: the walk still goes round.
    assert_eq!(g.find_path(from, to, &p).unwrap(), long);
}

/// #9535: an obstacle cuts by the solid parts of its model: drawn wider than those, or solid
/// only overhead, it leaves the ground there open. Never more than its bounds, and one
/// whose model says nothing keeps them.
#[test]
fn an_obstacle_cuts_by_what_is_solid_of_it() {
    type Part = ([f32; 3], [f32; 3]);
    let reach = |g: &NavGraph, large: bool| g.find_path(Place { space: W, pos: [450.0, 50.0, 0.0] }, Place { space: W, pos: [450.0, 850.0, 0.0] }, &PathParams { large, ..Default::default() }).is_ok();
    let block = |solid: Option<Vec<Part>>| {
        let mut g = graph(&[(grid(1, [0.0, 0.0], 9, 9, 100.0, &[], flat), W)]);
        let block = Obstacle { reference: BLOCK, space: W, position: [450.0, 450.0, 0.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0, bounds: ([-440.0, -40.0, 0.0], [440.0, 40.0, 290.0]), initially_enabled: false };
        g.set_obstacles(vec![block], |_| true);
        let stamp = g.obstacles_stamp();
        let fitted = g.fit_obstacles(|r| (r == BLOCK).then_some(0xBA5E), |base| solid.clone().filter(|_| base == 0xBA5E));
        assert_eq!(g.obstacles_stamp() != stamp, fitted > 0);
        // A large creature goes under no part, however high; with it gone the way is free.
        let wings_over = solid.as_ref().is_some_and(|s| s.iter().any(|p| p.1[0] - p.0[0] >= 880.0));
        assert_eq!(reach(&g, true), solid.is_some() && !wings_over);
        g.sync_obstacles([(BLOCK, false)]);
        assert!(reach(&g, true));
        g.sync_obstacles([(BLOCK, true)]);
        assert_eq!(g.obstacles[&BLOCK].cuts_now(), g.cut_triangles() + g.obstacles[&BLOCK].overhead.len() > 0);
        (fitted, g.obstacles[&BLOCK].tris.len(), g.cut_triangles(), reach(&g, false))
    };
    let hull = ([-140.0, -40.0, 0.0], [140.0, 40.0, 290.0]);
    let wings = |up: f32| ([-440.0, -40.0, up], [440.0, 40.0, 290.0]);
    let (fitted, whole, cut, open) = block(None);
    assert_eq!((fitted, cut, open), (0, whole, false), "a row of the grid from side to side");
    let (fitted, less, cut, open) = block(Some(vec![hull]));
    assert_eq!((fitted, cut, open), (1, less, true));
    assert!(less < whole / 2, "{less} of {whole}");
    // Wings a person walks under cut nothing more; lower ones do.
    assert_eq!(block(Some(vec![hull, wings(150.0)])), (1, less, less, true));
    assert_eq!(block(Some(vec![hull, wings(100.0)])), (0, whole, whole, false));
    // Two posts leave the ground between them open.
    let (_, posts, _, open) = block(Some(vec![([-440.0, -40.0, 0.0], [-260.0, 40.0, 290.0]), ([260.0, -40.0, 0.0], [440.0, 40.0, 290.0])]));
    assert!(posts > 0 && posts < whole && open);
    // Solid overhead only: it never cuts.
    assert_eq!(block(Some(vec![wings(150.0)])), (1, 0, 0, true));
    // Solid past its bounds: the bounds hold.
    assert_eq!(block(Some(vec![([-900.0; 3], [900.0; 3])])), (0, whole, whole, false));
}

/// #9535: a place on a scrap of ground that an obstacle's cut closes in: the open ground
/// round the obstacle is offered instead, not ground the navmesh does not join to it.
#[test]
fn a_place_an_obstacle_closes_in_has_open_ground_round_it() {
    // A second navmesh 10 units past the first's right edge, joined by nothing.
    let mut g = graph(&[(grid(1, [0.0, 0.0], 9, 9, 100.0, &[], flat), W), (grid(2, [910.0, 0.0], 3, 9, 100.0, &[], flat), W)]);
    let (from, to) = (Place { space: W, pos: [50.0, 450.0, 0.0] }, Place { space: W, pos: [450.0, 450.0, 0.0] });
    assert!(g.open_ground_round(to).is_empty(), "no obstacle");
    // Four walls round the middle.
    let frame = Obstacle { reference: BLOCK, space: W, position: [450.0, 450.0, 0.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0, bounds: ([-240.0, -240.0, 0.0], [240.0, 240.0, 90.0]), initially_enabled: false };
    g.set_obstacles(vec![frame], |_| true);
    let wall = |x: [f32; 2], y: [f32; 2]| ([x[0], y[0], 0.0], [x[1], y[1], 90.0]);
    let (whole, thin) = ([-240.0, 240.0], [[-240.0, -160.0], [160.0, 240.0]]);
    g.fit_obstacles(Some, |_| Some(vec![wall(thin[0], whole), wall(thin[1], whole), wall(whole, thin[0]), wall(whole, thin[1])]));
    let p = PathParams::default();
    assert!(g.nearest(W, to.pos, 64.0).is_some(), "the middle is open ground");
    assert!(matches!(g.find_path(from, to, &p), Err(crate::path::PathError::Unreachable { .. })));
    let round = g.open_ground_round(to);
    assert_eq!(round.len(), 1, "{round:?}");
    let away = (round[0].pos[0] - 450.0).hypot(round[0].pos[1] - 450.0);
    assert!((240.0..=300.0).contains(&away), "{round:?}");
    assert!(g.find_path(from, round[0], &p).is_ok());
    assert!(!g.on_cut_ground(to) && g.on_cut_ground(Place { space: W, pos: [250.0, 450.0, 0.0] }));
    g.sync_obstacles([(BLOCK, false)]);
    assert!(g.open_ground_round(to).is_empty(), "the obstacle is gone");
}

#[test]
fn ground_an_actor_keeps_off_is_named_too() {
    let (mut g, from, to) = two_joins();
    // The near join's two triangles.
    let join: Vec<usize> = (0..g.tris.len()).filter(|&t| { let c = g.centre(t as u32); (1000.0..2000.0).contains(&c[0]) && c[1] < 1000.0 }).collect();
    assert_eq!(join.len(), 2);
    for &t in &join {
        g.tris[t].flags |= tri_flags::NO_LARGE_CREATURES | tri_flags::WATER;
    }
    let big = PathParams { large: true, ..PathParams::default() };
    assert!(is_detour(&g.find_path(from, to, &big).unwrap(), from, to));
    let d = g.direct_way(from, to, &big).unwrap();
    assert_eq!((d.large, d.water, d.obstacles.len()), (2, 2, 0));
    // Not to swim: water costs it more than land, so the direct way's is named.
    let dry = PathParams { water_cost: 50.0, ..PathParams::default() };
    let d = g.direct_way(from, to, &dry).unwrap();
    assert_eq!((d.large, d.water), (0, 2));
}

#[test]
fn a_navmesh_with_no_direct_way_blames_nothing() {
    let wall: Vec<(usize, usize)> = (0..11).map(|j| (1, j)).collect();
    let g = graph(&[(grid(1, [0.0, 0.0], 3, 12, 1000.0, &wall, flat), W)]);
    let (from, to) = (Place { space: W, pos: [500.0, 500.0, 0.0] }, Place { space: W, pos: [2500.0, 500.0, 0.0] });
    let p = PathParams::default();
    let long = g.find_path(from, to, &p).unwrap();
    assert!(is_detour(&long, from, to));
    let d = g.direct_way(from, to, &p).unwrap();
    assert!((d.length - long.length).abs() < 1.0, "the long way is the only one");
    assert_eq!((d.obstacles.len(), d.doors.len(), d.large, d.water), (0, 0, 0, 0));
}
