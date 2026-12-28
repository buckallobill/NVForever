//! #10300: fighters on the two banks of a river with no way over. Synthetic data: cell C's
//! ground is two banks of 120 by 120 squares joined by water that the fighters, creatures
//! that do not swim, keep out of; by the walkable areas alone they can reach each other.

use super::*;
use fnv_nav::path::probe;

const NEAR: [u32; 3] = [R_SB_NOTHING, R_SB_WANDER, R_SB_OBJECTS];
const N: usize = 120;
const EDGE: f32 = N as f32 * 100.0;

/// Two banks and the river's square strips between them, in space C.
fn banks() -> NavGraph {
    let mut west = grid(1, [0.0, 0.0], N, 0.0);
    let mut east = grid(3, [EDGE + 200.0, 0.0], N, 0.0);
    // The river: one row of squares of 200 units along the banks' whole length.
    let rows = N / 2;
    let mut river = NavMeshRecord { form_id: 2, ..Default::default() };
    for j in 0..=rows {
        for x in [EDGE, EDGE + 200.0] {
            river.vertices.push([x, j as f32 * 200.0, 0.0]);
        }
    }
    let link = |m: &mut NavMeshRecord, t: usize, e: usize, to: u32, tt: usize| {
        m.triangles[t].flags |= 1 << e;
        m.triangles[t].edges[e] = m.edge_links.len() as i16;
        m.edge_links.push(fnv_nav::EdgeLink { kind: 0, navmesh: Some(to), triangle: tt as u16 });
    };
    for j in 0..rows {
        let (a, b, c, d) = ((2 * j) as u16, (2 * j + 1) as u16, (2 * j + 3) as u16, (2 * j + 2) as u16);
        let south = if j == 0 { -1 } else { (2 * j - 1) as i16 };
        let north = if j + 1 == rows { -1 } else { (2 * j + 2) as i16 };
        river.triangles.push(Triangle { v: [a, b, c], edges: [south, -1, (2 * j + 1) as i16], flags: tri_flags::WATER, cover: 0 });
        river.triangles.push(Triangle { v: [a, c, d], edges: [(2 * j) as i16, north, -1], flags: tri_flags::WATER, cover: 0 });
        // Each bank's square at the river's southern half of this one.
        let (w, e) = ((2 * j * N + N - 1) * 2, (2 * j * N) * 2 + 1);
        link(&mut west, w, 1, 2, 2 * j + 1);
        link(&mut river, 2 * j + 1, 2, 1, w);
        link(&mut east, e, 2, 2, 2 * j);
        link(&mut river, 2 * j, 1, 3, e);
    }
    NavGraph::assemble(&[(&west, Some(CELL_C), Some(C)), (&river, Some(CELL_C), Some(C)), (&east, Some(CELL_C), Some(C))])
}

/// The three near fighters are creatures without the Swims flag.
fn animals() -> Fixture {
    let mut f = fixture();
    for r in NEAR {
        let def = f.data.actors.get_mut(&f.refs.refs[&FormId(r)].base).unwrap();
        (def.sig, def.walks) = (*b"CREA", true);
    }
    f
}

/// Every near fighter fights the two on the far bank for `seconds`, each foe `step` units
/// further along the bank at every tick. The searches and the triangles they went through,
/// and the most triangles of one tick.
fn fight(s: &mut Sim, foes: &mut [(FormId, [f32; 3])], seconds: f64, step: f32) -> (u64, u64, u64) {
    let before = probe::on_this_thread();
    let mut most = 0;
    for _ in 0..(seconds * 2.0) as usize {
        s.game.tick();
        for (id, at) in foes.iter_mut() {
            at[1] += step;
            s.game.set_actor_place(*id, Some(FormId(CELL_C)), *at, 0.0).unwrap();
        }
        let (now, t) = (s.game.time, Timers::default());
        for me in NEAR.map(FormId) {
            let feet = s.feet(me.0);
            let a = s.game.awareness.actors.entry(me).or_default();
            a.at = Some(feet);
            for (i, (id, at)) in foes.iter().enumerate() {
                a.observe(*id, &Detection { value: 50.0 - i as f64, band: Band::Detected, ..Default::default() }, *at, now, &t);
            }
            a.settle(me, now, &t, true);
            a.combat_began = Some(now - fnv_ai::alert::COMBAT_REACTION_SECONDS - 1.0);
            if let Some(o) = s.game.awareness.tactics.out_of_reach.get_mut(&me) {
                o.helpless = true;
            }
            s.game.awareness.engage.insert(me, (100.0, 150.0));
        }
        let tick = probe::on_this_thread().1;
        s.ai.update_moved(&mut s.game, &s.nav, 0.5, &mut OnFoot);
        most = most.max(probe::on_this_thread().1 - tick);
    }
    let after = probe::on_this_thread();
    (after.0 - before.0, after.1 - before.1, most)
}

fn start(f: &Fixture) -> (Sim<'_>, [(FormId, [f32; 3]); 2]) {
    let mut s = sim(f, &NEAR);
    s.run(1.0);
    s.nav = banks();
    for (i, r) in NEAR.iter().enumerate() {
        let a = s.ai.agents.get_mut(&FormId(*r)).unwrap();
        (a.walker.feet, a.walker.follower) = ([EDGE - 850.0, 5_050.0 + 300.0 * i as f32, 0.0], None);
        assert!(s.game.keeps_out_of_water(FormId(*r)));
    }
    (s, [(FormId::PLAYER_REF, [EDGE + 1_150.0, 5_350.0, 0.0]), (FormId(R_TRAVEL), [EDGE + 1_350.0, 5_750.0, 0.0])])
}

fn flips(s: &Sim) -> (usize, usize) {
    let of = |want: fn(&AiEvent) -> bool| NEAR.iter().map(|r| s.events(*r).into_iter().filter(|e| want(e)).count()).sum();
    (of(|e| matches!(e, AiEvent::OutOfReach { .. })), of(|e| matches!(e, AiEvent::Reachable { .. })))
}

#[test]
fn two_groups_on_opposite_banks_do_not_search_again_and_again() {
    let f = animals();
    let (mut s, mut foes) = start(&f);
    let from = Place { space: C, pos: s.feet(NEAR[0]) };
    assert!(s.nav.can_reach(from, Place { space: C, pos: foes[0].1 }, &PathParams::default()), "one walkable area");
    // Half a minute of the fight.
    let (searches, triangles, most) = fight(&mut s, &mut foes, 30.0, 0.0);
    assert_eq!(flips(&s), (3, 0), "each finds its target out of reach, once: {:?}", s.events(NEAR[0]));
    // The ground is searched by the first alone, and no further than to where the banks are
    // told apart: 10,000 triangles, once without and once with the drops it could jump. Every
    // look after that costs nothing.
    assert!(searches > 6, "{searches} searches");
    assert_eq!((triangles, most), (20_000, 20_000), "triangles in all, and in one tick");
}

#[test]
fn foes_running_along_the_far_bank_are_looked_for_and_cost_nothing_more() {
    let f = animals();
    let (mut s, mut foes) = start(&f);
    let (_, triangles, _) = fight(&mut s, &mut foes, 20.0, 100.0);
    assert_eq!(flips(&s), (3, 0), "{:?}", s.events(NEAR[0]));
    assert_eq!(triangles, 20_000);
}

/// A locked gate across the only ford: what closes the way is a door, which the ground does
/// not know, so each look is a search of the whole bank. It is made once, and again only once
/// something has changed.
#[test]
fn a_way_a_locked_gate_closes_is_not_searched_for_again_until_something_changes() {
    let f = animals();
    let (mut s, mut foes) = start(&f);
    // The river runs dry, a gate along all of it.
    for t in &mut s.nav.tris {
        t.flags &= !tri_flags::WATER;
    }
    let gate = fnv_nav::InPlaceDoor {
        door: M1,
        space: C,
        position: [EDGE + 100.0, EDGE / 2.0, 0.0],
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        bounds: ([-4.0, -EDGE, -50.0], [4.0, EDGE, 200.0]),
    };
    s.nav.set_in_place_doors(vec![gate], |_| Some(DoorLock { level: 255, key: None }));
    let (searches, triangles, _) = fight(&mut s, &mut foes, 14.0, 0.0);
    assert_eq!(flips(&s), (3, 0), "{:?}", s.events(NEAR[0]));
    // Each of the three looks once for a way to each of the two.
    assert_eq!(searches, 6, "{triangles} triangles");
    let (searches, triangles, _) = fight(&mut s, &mut foes, 14.0, 0.0);
    assert_eq!(searches, 6, "and once more 16 s later: {triangles} triangles");
    // Unlocked, it is no longer in the way: the next look finds that.
    s.nav.set_door_lock(M1, None);
    fight(&mut s, &mut foes, 3.0, 0.0);
    assert_eq!(flips(&s).1, 3, "{:?}", s.events(NEAR[0]));
}

/// Whatever closes the way, a fighter goes after its target once there is one.
#[test]
fn a_foe_that_comes_over_is_reached_within_the_next_look() {
    let f = animals();
    let (mut s, mut foes) = start(&f);
    fight(&mut s, &mut foes, 20.0, 0.0);
    foes[0].1 = [EDGE - 2_050.0, 5_350.0, 0.0];
    fight(&mut s, &mut foes, 3.0, 0.0);
    assert!(flips(&s).1 >= 3, "{:?}", s.events(NEAR[0]));
}
