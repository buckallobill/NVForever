//! An actor nobody has seen yet is at its first package's place, not on its way there
//! (#10008; docs/spec-notes/packages.md §8.1). Synthetic data: a house (A), a street (B)
//! and a station (C) behind a door of the street. The actor's first package takes it home
//! to the street, but only from within 5,000 units; the second takes it to the station.

use super::*;
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::package::Location;
use fnv_script::vm::{ArgValue, Value};

const HOMECOMING: FormId = FormId(0xA20);
const TO_STATION: FormId = FormId(0xA21);
const DOOR_OUT: u32 = 0xF71;
const DOOR_IN: u32 = 0xF72;
const ACTOR: FormId = FormId(R_TRAVEL);

fn two_packages() -> Fixture {
    let mut f = fixture();
    let near = |r| Some(Location { kind: LocationKind::NearReference(Some(FormId(r))), radius: 0 });
    let mut home = f.data.package_defs[&FormId(P_TRAVEL_B)].clone();
    // Neither holds its actor: it may choose again on the way.
    home.flags = 0;
    let mut station = home.clone();
    home.location = near(MARK_B);
    // GetDistance (schemas/script/functions.json, condition 1).
    home.conditions = vec![Condition { function: 1, params: vec![ArgValue::Value(Value::Ref(MARK_B))], cmp: Cmp::Lt, rhs: Operand::Value(5000.0), or: false, run_on: RunOn::Subject }];
    station.location = near(MARK_C);
    f.data.package_defs.insert(HOMECOMING, home);
    f.data.package_defs.insert(TO_STATION, station);
    f.data.actors.get_mut(&FormId(N_TRAVEL)).unwrap().packages = vec![HOMECOMING, TO_STATION];
    f
}

/// [`nav`]'s house and street, with a door in the street's far corner to the station.
fn streets() -> NavGraph {
    let mut a = grid(1, [0.0, 0.0], 4, 0.0);
    let mut b = grid(2, [5000.0, 5000.0], 3, 50.0);
    let mut c = grid_of(3, [10000.0, 10000.0], 10, 100.0, 0.0);
    let (a_out, b_out) = (a.triangles.len() - 2, b.triangles.len() - 2);
    let link = |mesh: &mut NavMeshRecord, door, triangle: usize| {
        mesh.door_links.push(DoorLink { door, triangle: triangle as u16 });
        mesh.triangles[triangle].flags |= tri_flags::DOOR;
    };
    link(&mut a, DOOR_A, a_out);
    link(&mut b, DOOR_B, 0);
    link(&mut b, DOOR_OUT, b_out);
    link(&mut c, DOOR_IN, 0);
    let input = [(&a, Some(CELL_A), Some(A)), (&b, Some(CELL_B), Some(B)), (&c, Some(CELL_C), Some(C))];
    let mut g = NavGraph::assemble(&input);
    g.join_doors(&input, |door| match door {
        DOOR_A => Some((DOOR_B, [5050.0, 5030.0, 50.0], 0.5, B)),
        DOOR_B => Some((DOOR_A, [340.0, 340.0, 0.0], 3.0, A)),
        DOOR_OUT => Some((DOOR_IN, [10050.0, 10030.0, 0.0], 0.0, C)),
        DOOR_IN => Some((DOOR_OUT, [5250.0, 5230.0, 50.0], 0.0, B)),
        _ => None,
    });
    g
}

/// The actor in its house, `loaded` around the player, not updated yet.
fn handed_over<'a>(f: &'a Fixture, loaded: Space) -> Sim<'a> {
    let mut s = sim(f, &[R_TRAVEL]);
    s.nav = streets();
    s.ai.set_loaded(Some(fnv_ai::LoadedArea { space: loaded, cells: Default::default() }));
    s
}

/// As the engine does it (`residents.rs`): the frame that hands the actor over tells the
/// loaded area and updates it, still in the high process; the next frame sorts it into its
/// level (the game run of #10008 found the rule never applied when the level came first).
fn unseen<'a>(f: &'a Fixture, loaded: Space) -> Sim<'a> {
    let mut s = handed_over(f, loaded);
    s.run(0.5);
    if loaded != A {
        assert!(s.ai.set_level(&s.game, ACTOR, fnv_ai::ProcessLevel::Low));
    }
    s
}

fn chose_homecoming(s: &Sim) -> bool {
    s.events(R_TRAVEL).iter().any(|e| matches!(e, AiEvent::Package { package: Some(p) } if *p == HOMECOMING))
}

/// The street is loaded, as when the player walks into the town: the actor is in the
/// station without having come through the street, and stays there.
#[test]
fn an_actor_never_seen_is_at_its_first_packages_place_and_not_on_the_way() {
    let f = two_packages();
    let mut s = unseen(&f, B);
    s.run(fnv_ai::FAR_PROCESS_SECONDS as f64 * 5.0);
    let ev = s.events(R_TRAVEL);
    assert!(ev.iter().any(|e| matches!(e, AiEvent::StartedThere { package, from, to } if *package == TO_STATION && from.space == A && to.space == C)), "{ev:?}");
    assert!(!chose_homecoming(&s), "{ev:?}");
    let a = &s.ai.agents[&ACTOR];
    assert_eq!((a.walker.space, a.walker.travelled), (C, 0.0), "{ev:?}");
    assert_eq!(s.game.world.peek(ACTOR).unwrap().cell, Some(FormId(CELL_C)));
    assert_eq!(s.ai.process_stats.started_there, 1);
}

/// An hour waited before its first low-process update puts it there too.
#[test]
fn a_wait_before_its_first_update_puts_it_there_too() {
    let f = two_packages();
    let mut s = handed_over(&f, B);
    assert!(s.ai.set_level(&s.game, ACTOR, fnv_ai::ProcessLevel::Low));
    s.ai.pass_time(&mut s.game, &s.nav, 120.0, 0.5);
    let w = &s.ai.agents[&ACTOR].walker;
    assert_eq!((w.space, w.travelled), (C, 0.0), "{:?}", s.events(R_TRAVEL));
    assert!(!chose_homecoming(&s), "{:?}", s.events(R_TRAVEL));
}

/// A walk that would end in sight, or start there, is walked.
#[test]
fn nobody_appears_or_vanishes_in_the_loaded_area() {
    let f = two_packages();
    for loaded in [A, C] {
        let mut s = unseen(&f, loaded);
        s.run(fnv_ai::FAR_PROCESS_SECONDS as f64 + 1.0);
        let ev = s.events(R_TRAVEL);
        assert!(!ev.iter().any(|e| matches!(e, AiEvent::StartedThere { .. })), "{ev:?}");
        assert!(ev.iter().any(|e| matches!(e, AiEvent::Trip { .. })), "it sets off: {ev:?}");
    }
}

/// A co-op guest far from the host (#10218), beside the actor or beside its place: it walks,
/// and is not taken away from beside the guest or put down there.
fn walks_with_a_guest_at(guest: Space) {
    let f = two_packages();
    let area = |space| fnv_ai::LoadedArea { space, cells: Default::default() };
    let mut s = handed_over(&f, D);
    // Not the only place given: every one counts.
    s.ai.set_also_loaded(vec![area(B), area(guest)]);
    s.run(1.0);
    let ev = s.events(R_TRAVEL);
    assert!(!ev.iter().any(|e| matches!(e, AiEvent::StartedThere { .. })), "{ev:?}");
    assert!(ev.iter().any(|e| matches!(e, AiEvent::Trip { .. })), "it sets off: {ev:?}");
    assert_eq!((s.ai.agents[&ACTOR].walker.space, s.ai.process_stats.started_there), (A, 0), "{ev:?}");
}

#[test]
fn nobody_vanishes_beside_a_guest() {
    walks_with_a_guest_at(A);
}

#[test]
fn nobody_appears_beside_a_guest() {
    walks_with_a_guest_at(C);
}

/// A guest who is at neither end changes nothing, as no guest does.
#[test]
fn a_guest_elsewhere_changes_nothing() {
    let f = two_packages();
    let mut s = handed_over(&f, D);
    s.ai.set_also_loaded(vec![fnv_ai::LoadedArea { space: B, cells: Default::default() }]);
    s.run(0.5);
    assert_eq!((s.ai.agents[&ACTOR].walker.space, s.ai.process_stats.started_there), (C, 1), "{:?}", s.events(R_TRAVEL));
}

/// One that is not where it was placed (on its way when a save was made, or moved) goes on
/// from where it is.
#[test]
fn one_away_from_where_it_was_placed_walks_on() {
    let f = two_packages();
    let mut s = sim(&f, &[]);
    s.nav = streets();
    s.game.set_actor_place(ACTOR, Some(FormId(CELL_A)), [250.0, 250.0, 0.0], 0.0).unwrap();
    s.ai.add(&s.game, ACTOR).unwrap();
    s.ai.set_loaded(Some(fnv_ai::LoadedArea { space: B, cells: Default::default() }));
    assert!(s.ai.set_level(&s.game, ACTOR, fnv_ai::ProcessLevel::Low));
    s.run(fnv_ai::FAR_PROCESS_SECONDS as f64 + 1.0);
    let ev = s.events(R_TRAVEL);
    assert!(!ev.iter().any(|e| matches!(e, AiEvent::StartedThere { .. })), "{ev:?}");
    assert!(ev.iter().any(|e| matches!(e, AiEvent::Trip { .. })), "{ev:?}");
}

/// A locked door that opens in place on the way (Red, a captive behind one): it is there all
/// the same, wherever the door stands (here in the street the player is in).
#[test]
fn a_locked_door_that_opens_in_place_does_not_keep_it_from_its_first_place() {
    let mut f = two_packages();
    let door = f.refs.refs.get_mut(&FormId(M1)).unwrap();
    (door.cell, door.pos, door.lock) = (Some(FormId(CELL_B)), [5150.0, 5150.0, 50.0], unseen_doors::lock());
    let mut s = handed_over(&f, B);
    unseen_doors::lock_in_place(&mut s, B, [5150.0, 5150.0, 50.0]);
    s.run(0.5);
    let ev = s.events(R_TRAVEL);
    assert_eq!(s.ai.agents[&ACTOR].walker.space, C, "{ev:?}");
    assert!(!ev.iter().any(|e| matches!(e, AiEvent::Unreachable { .. })), "{ev:?}");
}

/// A locked load door keeps it out, here as anywhere [observed: base game, load door
/// 0x00158428, docs/spec-notes/packages.md §8.1].
#[test]
fn a_locked_load_door_keeps_it_from_its_first_place() {
    let f = two_packages();
    for loaded in [B, C] {
        let mut s = handed_over(&f, loaded);
        s.nav.set_door_lock(DOOR_OUT, Some(DoorLock { level: 255, key: None }));
        s.run(5.0);
        let ev = s.events(R_TRAVEL);
        assert_eq!(s.ai.agents[&ACTOR].walker.space, A, "{ev:?}");
        assert!(ev.iter().any(|e| matches!(e, AiEvent::Unreachable { package, .. } if *package == TO_STATION)), "{ev:?}");
        assert!(!ev.iter().any(|e| matches!(e, AiEvent::Trip { .. })), "the way through the lock is not told: {ev:?}");
    }
}

/// The walk of one whose way ends in sight is told once.
#[test]
fn a_walk_into_sight_is_told_once() {
    let f = two_packages();
    let mut s = handed_over(&f, C);
    s.run(1.0);
    let ev = s.events(R_TRAVEL);
    assert_eq!(ev.iter().filter(|e| matches!(e, AiEvent::Trip { .. })).count(), 1, "{ev:?}");
    assert_eq!(ev.iter().filter(|e| matches!(e, AiEvent::Package { .. })).count(), 1, "{ev:?}");
}

/// The place staged behind a seamless door gets its arrival after its actors' first update
/// has put them at their places: the arrival finds them there, moves nobody, and they are
/// where it would have put them had it come first (#10157).
#[test]
fn a_staged_arrival_after_the_first_update_changes_nothing() {
    let f = two_packages();
    let not_street = |p: Place| p.space != B;
    let standing = |s: &Sim| {
        let w = &s.ai.agents[&ACTOR].walker;
        (w.space, w.feet, w.heading, s.game.world.peek(ACTOR).unwrap().cell)
    };
    let mut first = handed_over(&f, B);
    assert!(first.ai.arrive_unseen(&mut first.game, &first.nav, ACTOR, &not_street, &not_street).is_some());

    let mut after = unseen(&f, B);
    assert_eq!(after.ai.process_stats.started_there, 1);
    assert_eq!(standing(&after), standing(&first));
    assert!(after.ai.arrive_unseen(&mut after.game, &after.nav, ACTOR, &not_street, &not_street).is_none());
    assert_eq!(standing(&after), standing(&first));

    // And the other way round: its first update leaves it where the arrival put it.
    let there = standing(&first);
    first.run(0.5);
    assert_eq!(standing(&first), there);
    assert_eq!(first.ai.process_stats.started_there, 0);
}
