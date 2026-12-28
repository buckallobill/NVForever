//! #10153: a creature flagged "Can't Open Doors" does not open a shut gate, passes one that
//! stands open, and goes on when a script or another actor opens it
//! (docs/spec-notes/packages.md §7.1). Synthetic data: an unlocked gate `M1` across cell A at
//! x = 200, between the traveller and its package's place, put into the same cell at x = 350.

use super::*;

const GATE: FormId = FormId(M1);

fn gate() -> fnv_nav::InPlaceDoor {
    fnv_nav::InPlaceDoor {
        door: M1,
        space: A,
        position: [200.0, 200.0, 0.0],
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        bounds: ([-4.0, -200.0, 0.0], [4.0, 200.0, 200.0]),
    }
}

/// Counts the doors the AI asks to be opened.
#[derive(Default)]
struct Opens(Vec<u32>);
impl fnv_ai::Mover for Opens {
    fn open(&mut self, _: FormId, door: u32) -> bool {
        self.0.push(door);
        true
    }
}

/// Plans the way and takes no step yet: the start lies close to the stop before the gate.
struct PlanOnly;
impl fnv_ai::Mover for PlanOnly {
    fn walk(&mut self, _: FormId, _: &mut fnv_nav::Walker, _: &NavGraph, _: f32) -> Option<fnv_nav::WalkEvent> {
        Some(fnv_nav::WalkEvent::Moved)
    }
}

fn plan(s: &mut Sim) {
    s.game.tick();
    s.ai.update_moved(&mut s.game, &s.nav, 0.5, &mut PlanOnly);
    assert!(s.events(R_TRAVEL).iter().any(|e| matches!(e, AiEvent::Trip { .. })), "{:?}", s.events(R_TRAVEL));
}

fn creature(f: &mut Fixture, open_as_placed: bool) {
    let base = f.refs.refs[&FormId(R_TRAVEL)].base;
    let def = f.data.actors.get_mut(&base).unwrap();
    (def.sig, def.cant_open_doors) = (*b"CREA", true);
    f.refs.refs.get_mut(&GATE).unwrap().open_by_default = open_as_placed;
    same_cell(f);
}

fn same_cell(f: &mut Fixture) {
    let place = f.refs.refs.get_mut(&FormId(MARK_B)).unwrap();
    (place.cell, place.stored_in, place.pos) = (Some(FormId(CELL_A)), Some(FormId(CELL_A)), [350.0, 50.0, 0.0]);
}

fn start(f: &Fixture) -> Sim<'_> {
    let mut s = sim(f, &[R_TRAVEL]);
    s.nav.set_in_place_doors(vec![gate()], |_| None);
    s.ai.apply_door_locks(&mut s.game, &mut s.nav);
    s
}

fn go(s: &mut Sim, seconds: f64) -> Vec<u32> {
    let mut m = Opens::default();
    for _ in 0..(seconds * 2.0) as usize {
        s.game.tick();
        s.ai.apply_doors_opened(&mut s.game);
        s.ai.update_moved(&mut s.game, &s.nav, 0.5, &mut m);
    }
    m.0
}

fn past(s: &Sim) -> bool {
    s.feet(R_TRAVEL)[0] > 204.0
}

#[test]
fn it_stays_behind_a_shut_gate_until_someone_opens_it() {
    let mut f = fixture();
    creature(&mut f, false);
    let mut s = start(&f);
    assert!(s.game.cant_open_doors(FormId(R_TRAVEL)));
    let opened = go(&mut s, 60.0);
    assert!(opened.is_empty() && !past(&s), "{opened:X?} {:?} {:?}", s.feet(R_TRAVEL), s.events(R_TRAVEL));
    s.game.set_ref_open(GATE, true).unwrap();
    go(&mut s, 20.0);
    assert!(past(&s), "{:?} {:?}", s.feet(R_TRAVEL), s.events(R_TRAVEL));
}

#[test]
fn it_passes_a_gate_placed_open() {
    let mut f = fixture();
    creature(&mut f, true);
    let mut s = start(&f);
    assert!(s.game.world.peek(GATE).is_none(), "untouched");
    go(&mut s, 20.0);
    assert!(past(&s), "{:?} {:?}", s.feet(R_TRAVEL), s.events(R_TRAVEL));
}

#[test]
fn a_gate_shut_before_it_gets_there_is_not_opened_again() {
    let mut f = fixture();
    creature(&mut f, true);
    let mut s = start(&f);
    plan(&mut s);
    s.game.set_ref_open(GATE, false).unwrap();
    let opened = go(&mut s, 30.0);
    assert!(!opened.contains(&M1) && !past(&s), "{opened:X?} {:?}", s.events(R_TRAVEL));
}

#[test]
fn one_without_the_flag_opens_it() {
    let mut f = fixture();
    same_cell(&mut f);
    let mut s = start(&f);
    let opened = go(&mut s, 30.0);
    assert!(opened.contains(&M1) && past(&s), "{opened:X?} {:?}", s.events(R_TRAVEL));
}

/// The shape of TTW's Evergreen Mills: a trigger before the gate opens it for the creature by
/// name, under a condition that is not read ahead. It sets out. At the gate still shut it is
/// turned back, once; it goes on as soon as the trigger has opened it.
#[test]
fn a_trigger_that_opens_the_gate_for_it_by_name_lets_it_set_out() {
    use fnv_game::game::event;
    use fnv_script::vm::Value;
    for fires in [true, false] {
        let source = "scn GateTrigger\nbegin OnTriggerEnter\nif IsActionRef TravellerRef\nM1.SetOpenState 1\nendif\nend\n";
        let mut f = fixture_with_trigger_for_locked_m1(source);
        f.refs.refs.get_mut(&GATE).unwrap().lock = None;
        creature(&mut f, false);
        let mut s = start(&f);
        let actor = FormId(R_TRAVEL);
        assert!(s.game.trigger_opens_door_for(actor, GATE));
        plan(&mut s);
        if fires {
            s.game.ref_event(FormId(M2), event::ON_TRIGGER_ENTER, Some(Value::Ref(actor.0)), Some(actor));
            assert!(s.game.world.get(GATE).unwrap().open);
        }
        let opened = go(&mut s, 60.0);
        let refused = s.events(R_TRAVEL).iter().filter(|e| matches!(e, AiEvent::DoorRefused { .. })).count();
        // The start is within reach of the gate, so it is asked before the trigger fires.
        assert_eq!((past(&s), refused), (fires, 1), "{:?}", s.events(R_TRAVEL));
        assert!(fires || !opened.contains(&M1), "it opens nothing itself");
    }
}

/// The shape of the cage's trigger in TTW (doors.md §5.5): the action reference kept in a local and
/// compared, SetOpenState on the gate, both only once the generator (`M3` here) is destroyed,
/// and a GameMode block that repeats the opening. While the generator is whole there is no way
/// for the creature, so it does not walk up to the gate for nothing.
#[test]
fn a_trigger_that_waits_for_a_destroyed_generator_opens_no_way_before() {
    use fnv_game::game::event;
    use fnv_script::vm::Value;
    let source = "scn CageTrigger\nref who\nshort again\nfloat timer\nbegin OnTriggerEnter\nset who to GetActionRef\nif M3.GetDestroyed == 1\nif who == TravellerRef\nM1.SetOpenState 1\nset timer to 3\nset again to 1\nendif\nendif\nend\nbegin GameMode\nif again == 1\nif timer > 0\nset timer to timer - GetSecondsPassed\nelse\nM1.SetOpenState 1\nset again to 0\nendif\nendif\nend\n";
    let mut f = fixture_with_trigger_for_locked_m1(source);
    f.refs.refs.get_mut(&GATE).unwrap().lock = None;
    creature(&mut f, false);
    let mut s = start(&f);
    let actor = FormId(R_TRAVEL);
    let enter = |s: &mut Sim| s.game.ref_event(FormId(M2), event::ON_TRIGGER_ENTER, Some(Value::Ref(actor.0)), Some(actor));
    go(&mut s, 30.0);
    enter(&mut s);
    assert!(!s.game.trigger_opens_door_for(actor, GATE) && !s.game.world.get(GATE).unwrap().open);
    assert!(!s.events(R_TRAVEL).iter().any(|e| matches!(e, AiEvent::Trip { .. } | AiEvent::DoorRefused { .. })), "{:?}", s.events(R_TRAVEL));
    // Destroyed: the package, taken up again as the original's script has it, finds a way.
    s.game.extra.entry(FormId(M3)).or_default().destroyed = true;
    assert!(s.game.trigger_opens_door_for(actor, GATE));
    assert!(!s.game.trigger_opens_door_for(FormId(R_IN), GATE), "for the one it names alone");
    let mut s = start(&f);
    s.game.extra.entry(FormId(M3)).or_default().destroyed = true;
    plan(&mut s);
    enter(&mut s);
    assert!(s.game.world.get(GATE).unwrap().open);
    go(&mut s, 60.0);
    assert!(past(&s), "{:?}", s.events(R_TRAVEL));
}
