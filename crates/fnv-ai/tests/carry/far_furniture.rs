//! Furniture a package gives an actor that is at its package's place already, but far from
//! the furniture (#10115; docs/spec-notes/furniture.md §7): it walks there first. Synthetic
//! data: cell C, its chair, and packages whose radius takes in the whole cell.

use super::*;
use fnv_game::package::{Location, PackageType};

const ACTOR: FormId = FormId(R_SLEEP_C);
const SEAT: FormId = FormId(CHAIR_C);
const SEAT_AT: [f32; 3] = [10700.0, 10500.0, 0.0];
/// 790 units from the chair.
const START: [f32; 3] = [10050.0, 10950.0, 0.0];

fn given(ty: PackageType, kind: LocationKind, radius: i32) -> Fixture {
    let mut f = fixture();
    f.refs.refs.get_mut(&ACTOR).unwrap().pos = START;
    let def = f.data.package_defs.get_mut(&FormId(P_SLEEP_C)).unwrap();
    def.ty = ty;
    def.location = Some(Location { kind, radius });
    f
}

fn near_seat() -> Fixture {
    given(PackageType::Travel, LocationKind::NearReference(Some(SEAT)), 2000)
}

fn trips(s: &Sim) -> usize {
    s.events(R_SLEEP_C).iter().filter(|e| matches!(e, AiEvent::Trip { .. })).count()
}

fn far(s: &Sim) -> Vec<bool> {
    s.events(R_SLEEP_C).iter().filter_map(|e| if let AiEvent::FurnitureFar { way, .. } = e { Some(way.is_some()) } else { None }).collect()
}

/// Every update: furniture is never asked for from out of the engine's reach.
fn run_near(s: &mut Sim, seconds: f64) {
    for _ in 0..(seconds * 2.0) as usize {
        s.run(0.5);
        if s.ai.agents[&ACTOR].using == Some(SEAT) {
            assert!(dist(s.feet(R_SLEEP_C), SEAT_AT) <= 256.0, "used from {:?}", s.feet(R_SLEEP_C));
        }
    }
}

#[test]
fn an_actor_within_a_wide_radius_walks_to_its_furniture_and_then_uses_it() {
    for (ty, kind) in [
        (PackageType::Travel, LocationKind::NearReference(Some(SEAT))),
        (PackageType::Eat, LocationKind::NearReference(Some(SEAT))),
        (PackageType::Eat, LocationKind::InCell(Some(FormId(CELL_C)))),
    ] {
        let f = given(ty, kind, 2000);
        let mut s = sim(&f, &[R_SLEEP_C]);
        run_near(&mut s, 60.0);
        assert_eq!(s.ai.agents[&ACTOR].using, Some(SEAT), "{ty:?} {:?}", s.events(R_SLEEP_C));
        assert_eq!((trips(&s), far(&s)), (1, vec![true]), "{ty:?}");
    }
}

/// The chair stands on a floor of its own: no walk, not even one asked for again.
#[test]
fn furniture_with_no_way_to_it_is_left_alone() {
    let f = near_seat();
    let mut s = sim(&f, &[R_SLEEP_C]);
    let here = grid_of(3, [10000.0, 10600.0], 4, 100.0, 0.0);
    let there = grid_of(4, [10600.0, 10400.0], 1, 100.0, 0.0);
    s.nav = NavGraph::assemble(&[(&here, Some(CELL_C), Some(C)), (&there, Some(CELL_C), Some(C))]);
    s.run(120.0);
    assert_eq!((trips(&s), far(&s)), (0, vec![false]), "{:?}", s.events(R_SLEEP_C));
    assert_eq!(s.ai.agents[&ACTOR].using, None);
    assert!(dist(s.feet(R_SLEEP_C), START) < 1.0);
}

/// The player sits down first: it waits by the chair, with no walking to and fro, and
/// takes it once it is free.
#[test]
fn a_seat_taken_on_the_way_is_waited_for() {
    let f = near_seat();
    let mut s = sim(&f, &[R_SLEEP_C]);
    s.run(2.0);
    player_on(&mut s, Some(CHAIR_C));
    s.run(60.0);
    assert_eq!((trips(&s), s.ai.agents[&ACTOR].using), (1, None), "{:?}", s.events(R_SLEEP_C));
    player_on(&mut s, None);
    run_near(&mut s, 30.0);
    assert_eq!((trips(&s), s.ai.agents[&ACTOR].using), (1, Some(SEAT)));
}

/// Taken before it set off: it stays, and walks there once the seat is free.
#[test]
fn a_far_seat_that_comes_free_is_walked_to() {
    let f = near_seat();
    let mut s = sim(&f, &[R_SLEEP_C]);
    player_on(&mut s, Some(CHAIR_C));
    s.run(30.0);
    assert_eq!((trips(&s), s.ai.agents[&ACTOR].using), (0, None));
    player_on(&mut s, None);
    run_near(&mut s, 60.0);
    assert_eq!((trips(&s), s.ai.agents[&ACTOR].using), (1, Some(SEAT)));
}

/// A restrained actor is not walked anywhere.
#[test]
fn a_restrained_actor_stays_where_it_is() {
    let f = near_seat();
    let mut s = sim(&f, &[R_SLEEP_C]);
    s.game.extra.entry(ACTOR).or_default().restrained = true;
    s.run(30.0);
    assert_eq!(trips(&s), 0);
    assert!(far(&s).is_empty());
    assert!(dist(s.feet(R_SLEEP_C), START) < 1.0);
}
