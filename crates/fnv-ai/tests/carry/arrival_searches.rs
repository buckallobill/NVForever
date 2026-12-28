//! An arrival looks for no way twice: what [`fnv_ai::Ai::arrive_unseen`] searched for, the
//! actor's next update does not search for again (#9464). Counted, not timed: a search is
//! not split over frames, so its cost must be paid once. Synthetic data: the house (A), the
//! street (B) and the station (C) of `first_place.rs`.

use super::*;
use fnv_nav::path::probe;

const ACTOR: FormId = FormId(R_TRAVEL);

/// The searches of `act`.
fn searches<T>(act: impl FnOnce() -> T) -> (T, u64) {
    let before = probe::on_this_thread().0;
    let out = act();
    (out, probe::on_this_thread().0 - before)
}

/// Its way ends in sight, so it is left where it is: it walks the way already found.
#[test]
fn one_left_to_walk_walks_the_way_the_arrival_found() {
    let f = fixture();
    let mut s = sim(&f, &[R_TRAVEL]);
    let (put, n) = searches(|| s.ai.arrive_unseen(&mut s.game, &s.nav, ACTOR, &|p| p.space == A, &|p| p.space != B));
    assert_eq!((put, n), (None, 1));
    let ((), again) = searches(|| s.run(2.0));
    assert_eq!(again, 0, "the same search is not made twice");
    assert!(s.ai.agents[&ACTOR].walker.travelled > 0.0, "it walks");
}

/// Put at its package's place, it has nothing left to look for.
#[test]
fn one_put_at_its_place_searches_no_more() {
    let f = fixture();
    let mut s = sim(&f, &[R_TRAVEL]);
    let (put, n) = searches(|| s.ai.arrive_unseen(&mut s.game, &s.nav, ACTOR, &|p| p.space == A, &|p| p.space == B));
    assert!(put.is_some());
    assert_eq!(n, 1);
    let ((), again) = searches(|| s.run(2.0));
    assert_eq!(again, 0);
}

/// The dear kind of search, one that finds no way (here over ground cut in two by water the
/// actor keeps out of): its package is set aside, not looked for again in the next updates.
#[test]
fn a_way_not_found_is_not_looked_for_again_at_once() {
    let mut f = fixture();
    let def = f.data.actors.get_mut(&FormId(N_TRAVEL)).unwrap();
    (def.sig, def.walks) = (*b"CREA", true);
    let mut s = sim(&f, &[R_TRAVEL]);
    assert!(s.game.keeps_out_of_water(ACTOR));
    let mut a = grid(1, [0.0, 0.0], 4, 0.0);
    for t in &mut a.triangles[16..24] {
        t.flags |= tri_flags::WATER;
    }
    let mut b = grid(2, [5000.0, 5000.0], 3, 50.0);
    let a_out = a.triangles.len() - 2;
    for (m, door, t) in [(&mut a, DOOR_A, a_out), (&mut b, DOOR_B, 0)] {
        m.door_links.push(DoorLink { door, triangle: t as u16 });
        m.triangles[t].flags |= tri_flags::DOOR;
    }
    let input = [(&a, Some(CELL_A), Some(A)), (&b, Some(CELL_B), Some(B))];
    s.nav = NavGraph::assemble(&input);
    s.nav.join_doors(&input, |door| match door {
        DOOR_A => Some((DOOR_B, [5050.0, 5030.0, 50.0], 0.5, B)),
        DOOR_B => Some((DOOR_A, [340.0, 340.0, 0.0], 3.0, A)),
        _ => None,
    });
    let (put, n) = searches(|| s.ai.arrive_unseen(&mut s.game, &s.nav, ACTOR, &|_| true, &|_| true));
    assert_eq!(put, None);
    assert!(n > 0, "it did look");
    let ((), again) = searches(|| s.run(2.0));
    assert_eq!(again, 0, "{:?}", s.events(R_TRAVEL));
    assert!(s.events(R_TRAVEL).iter().any(|e| matches!(e, AiEvent::Unreachable { .. })), "{:?}", s.events(R_TRAVEL));
}
