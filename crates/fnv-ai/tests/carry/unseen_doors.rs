//! Locked doors and an actor nobody sees (#10201; docs/spec-notes/packages.md §8.1): one that
//! opens in place does not close its way while no player is there, a load door does. Synthetic
//! data: [`nav`]'s two places joined by the load door A to B, and a made-up door across A.

use super::*;
use fnv_ai::LoadedArea;
use fnv_sim::refs::{Lock, Teleport};

const ACTOR: FormId = FormId(R_TRAVEL);
const DOOR: FormId = FormId(M1);

fn area(space: Space) -> LoadedArea {
    LoadedArea { space, cells: Default::default() }
}

/// A locked door that opens in place stands across `space` at `at`: the reference M1, which
/// the fixture has there and locked.
pub(super) fn lock_in_place(s: &mut Sim, space: Space, at: [f32; 3]) {
    s.nav.set_in_place_doors(
        vec![fnv_nav::InPlaceDoor {
            door: M1, space, position: at,
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0,
            bounds: ([-4.0, -200.0, 0.0], [4.0, 200.0, 200.0]),
        }],
        |_| Some(DoorLock { level: 100, key: None }),
    );
    s.ai.apply_door_locks(&mut s.game, &mut s.nav);
    assert!(s.nav.door_locks.contains_key(&M1));
}

/// The lock [`lock_in_place`]'s door has.
pub(super) fn lock() -> Option<Lock> {
    Some(Lock { level: 100, key: None, leveled: false })
}

fn shut_room() -> Fixture {
    let mut f = fixture();
    f.refs.refs.get_mut(&DOOR).unwrap().lock = lock();
    f
}

/// Where the actor stands in A: not where it was placed, so that it walks from the first
/// update on instead of being put at its place (`first_place`).
const HERE: [f32; 3] = [50.0, 150.0, 0.0];

fn walker(f: &Fixture) -> Sim<'_> {
    let mut s = sim(f, &[]);
    s.game.set_actor_place(ACTOR, Some(FormId(CELL_A)), HERE, 0.0).unwrap();
    s.ai.add(&s.game, ACTOR).unwrap();
    s
}

/// The actor in A with the locked door between it and the way out, `loaded` around the player.
fn behind_it(f: &Fixture, loaded: Space) -> Sim<'_> {
    let mut s = walker(f);
    lock_in_place(&mut s, A, [200.0, 200.0, 0.0]);
    s.ai.set_loaded(Some(area(loaded)));
    s
}

fn arrived(s: &Sim) -> bool {
    s.ai.agents[&ACTOR].walker.space == B && dist(s.feet(R_TRAVEL), [5250.0, 5250.0, 50.0]) < 5.0
}

fn shut_out(s: &Sim) -> bool {
    s.events(R_TRAVEL).iter().any(|e| matches!(e, AiEvent::Unreachable { package, .. } if package.0 == P_TRAVEL_B))
}

/// The player far away: through, and the lock stays on.
#[test]
fn a_locked_door_that_opens_in_place_lets_an_unseen_actor_through() {
    let f = shut_room();
    let mut s = behind_it(&f, D);
    s.run(40.0);
    assert!(arrived(&s), "{:?} {:?}", s.feet(R_TRAVEL), s.events(R_TRAVEL));
    assert!(s.events(R_TRAVEL).iter().any(|e| matches!(e, AiEvent::Trip { .. })), "it walked");
    assert!(s.game.world.lock_of(DOOR).unwrap().locked, "the lock stays on");
}

/// The player there, or a co-op guest there: shut, as before.
#[test]
fn it_stays_shut_where_a_player_or_a_guest_is() {
    let f = shut_room();
    for guest in [false, true] {
        let mut s = behind_it(&f, if guest { D } else { A });
        if guest {
            s.ai.set_also_loaded(vec![area(C), area(A)]);
        }
        s.run(40.0);
        assert!(shut_out(&s), "guest={guest}: {:?}", s.events(R_TRAVEL));
        // Its next package has its place in the same room: it goes there instead.
        assert_eq!(s.ai.agents[&ACTOR].walker.space, A, "guest={guest}");
        assert!(s.feet(R_TRAVEL)[0] < 196.0, "guest={guest}: {:?}", s.feet(R_TRAVEL));
    }
}

/// The player comes in while it is on its way: turned back at the door.
#[test]
fn a_player_coming_in_has_the_lock_count_again() {
    let f = shut_room();
    let mut s = behind_it(&f, D);
    s.run(0.5);
    assert_eq!(s.ai.agents[&ACTOR].activity, Activity::Travelling);
    s.ai.set_loaded(Some(area(A)));
    s.run(40.0);
    let ev = s.events(R_TRAVEL);
    assert!(ev.iter().any(|e| matches!(e, AiEvent::DoorRefused { door } if *door == DOOR)), "{ev:?}");
    assert_eq!(s.ai.agents[&ACTOR].walker.space, A);
    assert!(s.feet(R_TRAVEL)[0] < 196.0, "{:?}", s.feet(R_TRAVEL));
}

/// The player leaves an actor the door kept in: its package comes back at once, one time
/// only, and it goes.
#[test]
fn the_player_leaving_brings_the_package_back() {
    let f = shut_room();
    let mut s = behind_it(&f, A);
    s.run(1.0);
    assert!(shut_out(&s), "{:?}", s.events(R_TRAVEL));
    assert_eq!(s.ai.apply_doors_opened(&mut s.game), None, "still there");
    s.ai.set_loaded(Some(area(D)));
    assert_eq!(s.ai.apply_doors_opened(&mut s.game), Some(vec![ACTOR]));
    assert_eq!(s.ai.apply_doors_opened(&mut s.game), None, "once");
    s.run(40.0);
    assert!(arrived(&s), "{:?} {:?}", s.feet(R_TRAVEL), s.events(R_TRAVEL));
}

/// A creature flagged "Can't Open Doors" (#10153) stays behind a shut door that opens in place
/// with nobody there too, and its package does not come back when the player leaves. One
/// without the flag goes through.
#[test]
fn a_creature_that_opens_no_doors_stays_behind_it_unseen_too() {
    for flagged in [false, true] {
        let mut f = shut_room();
        let base = f.refs.refs[&ACTOR].base;
        let def = f.data.actors.get_mut(&base).unwrap();
        (def.sig, def.cant_open_doors) = (*b"CREA", flagged);
        // Its place lies in the same room, beyond the door.
        let place = f.refs.refs.get_mut(&FormId(MARK_B)).unwrap();
        (place.cell, place.stored_in, place.pos) = (Some(FormId(CELL_A)), Some(FormId(CELL_A)), [350.0, 50.0, 0.0]);
        let mut s = behind_it(&f, D);
        s.run(40.0);
        assert_eq!(s.feet(R_TRAVEL)[0] > 204.0, !flagged, "{:?} {:?}", s.feet(R_TRAVEL), s.events(R_TRAVEL));
        let mut s = behind_it(&f, A);
        s.run(1.0);
        assert!(shut_out(&s), "flagged={flagged}: {:?}", s.events(R_TRAVEL));
        s.ai.set_loaded(Some(area(D)));
        assert_eq!(s.ai.apply_doors_opened(&mut s.game).is_some(), !flagged);
    }
}

/// The load door out of A locked: shut wherever the player is, unless the actor's own base
/// owns the door.
#[test]
fn a_locked_load_door_stops_an_actor_seen_or_not() {
    let mut f = fixture();
    let mut door = f.refs.get(FormId(DOOR_A)).unwrap().clone();
    door.lock = Some(Lock { level: 50, key: None, leveled: false });
    door.teleport = Some(Teleport { door: FormId(DOOR_B), pos: [5050.0, 5030.0, 50.0], rot: [0.0; 3], no_alarm: false });
    f.refs.refs.insert(door.id, door);
    for owner in [None, Some(FormId(N_IN)), Some(FormId(N_TRAVEL))] {
        for loaded in [A, B, D] {
            let mut s = walker(&f);
            s.nav.set_door_lock(DOOR_A, Some(DoorLock { level: 50, key: None }));
            s.ai.apply_door_locks(&mut s.game, &mut s.nav);
            s.ai.set_loaded(Some(area(loaded)));
            s.game.world.get(FormId(DOOR_A)).unwrap().extra.owner = owner;
            s.run(40.0);
            let ev = s.events(R_TRAVEL);
            if owner == Some(FormId(N_TRAVEL)) {
                assert!(arrived(&s), "{loaded:?}: {ev:?}");
            } else {
                assert!(shut_out(&s), "{owner:?} {loaded:?}: {ev:?}");
                assert_eq!(s.ai.agents[&ACTOR].walker.space, A, "{owner:?} {loaded:?}");
            }
        }
    }
}
