//! #10227, #10153: a fighter that can neither reach nor strike its target turns to an enemy
//! it has a way to, and one behind a closed gate is not found within reach again and again
//! (docs/design/combat-ai.md §24). Synthetic data: cell C is flat from (10000, 10000) to
//! (11000, 11000); the fighter `R_SB_NOTHING` stands at (10450, 10450).

use super::*;
use fnv_game::awareness::Cause;

const ME: FormId = FormId(R_SB_NOTHING);
const OTHER: FormId = FormId(R_SB_WANDER);
/// Far off the navmesh.
const AWAY: [f32; 3] = [20000.0, 20000.0, 0.0];

/// A fight in which the fighter detects `foes`, each with its detection value and place,
/// and attacks from 100 units. `helpless`: the combat AI finds that it cannot strike a target
/// out of its reach either.
fn fight(s: &mut Sim, foes: &[(FormId, f64, [f32; 3])], helpless: bool, seconds: f64) {
    fight_by(s, foes, helpless, seconds, 0.5, &mut OnFoot);
}

/// `step`: how long each of its walks lasts, seconds; a door is asked from as far as one goes.
fn fight_by(s: &mut Sim, foes: &[(FormId, f64, [f32; 3])], helpless: bool, seconds: f64, step: f32, mover: &mut dyn fnv_ai::Mover) {
    for _ in 0..(seconds * 2.0) as usize {
        s.game.tick();
        for (id, _, at) in foes {
            if let Some(a) = s.ai.agents.get_mut(id) {
                a.walker.feet = *at;
            }
            s.game.set_actor_place(*id, Some(FormId(CELL_C)), *at, 0.0).unwrap();
        }
        let (now, t) = (s.game.time, Timers::default());
        let feet = s.feet(R_SB_NOTHING);
        let a = s.game.awareness.actors.entry(ME).or_default();
        a.at = Some(feet);
        for (id, value, at) in foes {
            a.observe(*id, &Detection { value: *value, band: Band::Detected, ..Default::default() }, *at, now, &t);
        }
        a.settle(ME, now, &t, true);
        a.combat_began = Some(now - fnv_ai::alert::COMBAT_REACTION_SECONDS - 1.0);
        if let Some(o) = s.game.awareness.tactics.out_of_reach.get_mut(&ME) {
            o.helpless = helpless;
        }
        s.game.awareness.engage.insert(ME, (100.0, 150.0));
        s.ai.update_moved(&mut s.game, &s.nav, step, mover);
    }
}

fn target(s: &Sim) -> Option<FormId> {
    s.game.awareness.actors[&ME].combat_target().map(|(id, _)| id)
}

fn turns(s: &Sim) -> Vec<(FormId, FormId, bool)> {
    s.events(R_SB_NOTHING).iter().filter_map(|e| if let AiEvent::TurnsTo { from, to, struck, .. } = e { Some((*from, *to, *struck)) } else { None }).collect()
}

fn marks(s: &Sim) -> usize {
    s.events(R_SB_NOTHING).iter().filter(|e| matches!(e, AiEvent::OutOfReach { .. })).count()
}

fn found_again(s: &Sim) -> usize {
    s.events(R_SB_NOTHING).iter().filter(|e| matches!(e, AiEvent::Reachable { .. })).count()
}

#[test]
fn a_fighter_turns_from_a_target_with_no_way_to_it_to_one_it_can_reach() {
    let f = fixture();
    let mut s = sim(&f, &[R_SB_NOTHING, R_SB_WANDER]);
    s.run(1.0);
    // The player, detected far better, stands where no way leads; the other enemy does not.
    let near = [10500.0, 10900.0, 0.0];
    let foes = [(FormId::PLAYER_REF, 400.0, AWAY), (OTHER, 5.0, near)];
    fight(&mut s, &foes, true, 1.0);
    assert_eq!(target(&s), Some(FormId::PLAYER_REF), "the first choice is by detection, as before");
    fight(&mut s, &foes, true, 8.0);
    assert_eq!(turns(&s), vec![(FormId::PLAYER_REF, OTHER, false)], "{:?}", s.events(R_SB_NOTHING));
    // It stays with that one, however high the other's value, and goes to it.
    fight(&mut s, &foes, true, 20.0);
    assert_eq!(target(&s), Some(OTHER));
    assert_eq!((turns(&s).len(), marks(&s)), (1, 1), "{:?}", s.events(R_SB_NOTHING));
    assert!(dist(s.feet(R_SB_NOTHING), near) < 150.0, "{:?}", s.feet(R_SB_NOTHING));
    // There is a way to the player again: the fight goes by detection as before.
    let foes = [(FormId::PLAYER_REF, 400.0, [10100.0, 10100.0, 0.0]), (OTHER, 5.0, near)];
    fight(&mut s, &foes, true, 8.0);
    assert_eq!(target(&s), Some(FormId::PLAYER_REF), "{:?}", s.events(R_SB_NOTHING));
}

#[test]
fn the_enemy_hitting_it_comes_first() {
    let f = fixture();
    let mut s = sim(&f, &[R_SB_NOTHING, R_SB_WANDER, R_SB_OBJECTS]);
    s.run(1.0);
    let third = FormId(R_SB_OBJECTS);
    // The nearest is not the one that strikes it.
    let foes = [(third, 400.0, AWAY), (OTHER, 6.0, [10450.0, 10560.0, 0.0]), (FormId::PLAYER_REF, 5.0, [10800.0, 10800.0, 0.0])];
    fight(&mut s, &foes, true, 1.0);
    let (now, t) = (s.game.time, Timers::default());
    s.game.awareness.actors.get_mut(&ME).unwrap().alarm(FormId::PLAYER_REF, [10800.0, 10800.0, 0.0], 0.0, Cause::Hurt, now, &t);
    fight(&mut s, &foes, true, 6.0);
    assert_eq!(turns(&s), vec![(third, FormId::PLAYER_REF, true)], "{:?}", s.events(R_SB_NOTHING));
    assert_eq!(target(&s), Some(FormId::PLAYER_REF));
}

#[test]
fn a_gunman_that_still_strikes_its_target_does_not_turn() {
    let f = fixture();
    let mut s = sim(&f, &[R_SB_NOTHING, R_SB_WANDER]);
    s.run(1.0);
    let foes = [(FormId::PLAYER_REF, 400.0, AWAY), (OTHER, 5.0, [10500.0, 10900.0, 0.0])];
    fight(&mut s, &foes, false, 12.0);
    assert_eq!(marks(&s), 1);
    assert!(turns(&s).is_empty(), "{:?}", s.events(R_SB_NOTHING));
    assert_eq!(target(&s), Some(FormId::PLAYER_REF));
}

#[test]
fn with_nobody_in_reach_it_keeps_the_target_it_has() {
    let f = fixture();
    let mut s = sim(&f, &[R_SB_NOTHING, R_SB_WANDER]);
    s.run(1.0);
    let foes = [(FormId::PLAYER_REF, 400.0, AWAY), (OTHER, 5.0, [-20000.0, -20000.0, 0.0])];
    fight(&mut s, &foes, true, 12.0);
    assert!(turns(&s).is_empty(), "{:?}", s.events(R_SB_NOTHING));
    assert_eq!(target(&s), Some(FormId::PLAYER_REF));
}

/// The target stands inside the bounds of a locked gate that opens in place: the walkable
/// areas join, and no way leads there (#10153: "can reach … again" every 2 s, and "no way to
/// it, twice" after each).
#[test]
fn a_target_behind_a_closed_gate_stays_out_of_reach_until_it_opens() {
    let f = fixture();
    let mut s = sim(&f, &[R_SB_NOTHING]);
    let gate = fnv_nav::InPlaceDoor {
        door: M1,
        space: C,
        position: [10500.0, 10900.0, 0.0],
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        bounds: ([-200.0, -200.0, -50.0], [200.0, 200.0, 200.0]),
    };
    s.nav.set_in_place_doors(vec![gate.clone()], |_| Some(DoorLock { level: 255, key: None }));
    s.run(1.0);
    let foes = [(FormId::PLAYER_REF, 5.0, [10500.0, 10900.0, 0.0])];
    let (from, to) = (Place { space: C, pos: s.feet(R_SB_NOTHING) }, Place { space: C, pos: [10500.0, 10820.0, 0.0] });
    assert!(s.nav.can_reach(from, to, &PathParams::default()), "by the walkable areas alone");
    assert!(s.nav.find_path(from, to, &PathParams::default()).is_err(), "and no way");
    fight(&mut s, &foes, true, 20.0);
    assert_eq!((marks(&s), found_again(&s)), (1, 0), "{:?}", s.events(R_SB_NOTHING));
    // Opened, it is reached within the next look.
    s.nav.set_in_place_doors(vec![], |_| None);
    fight(&mut s, &foes, true, 3.0);
    assert_eq!(found_again(&s), 1, "{:?}", s.events(R_SB_NOTHING));
}

/// A cage in cell C: the fighter, a creature that cannot open doors, west of a shut gate
/// (`M1`) across the cell at x = 10650. The trigger `M2` opens it for the fighter by name once
/// the generator `M3` is destroyed (docs/spec-notes/doors.md §5.5).
fn cage() -> Fixture {
    let source = "scn CageTrigger\nref who\nbegin OnTriggerEnter\nset who to GetActionRef\nif M3.GetDestroyed == 1\nif who == StatueRef\nM1.SetOpenState 1\nendif\nendif\nend\n";
    let mut f = fixture_with_trigger_for_locked_m1(source);
    f.refs.refs.get_mut(&FormId(M1)).unwrap().lock = None;
    let def = f.data.actors.get_mut(&f.refs.refs[&ME].base).unwrap();
    (def.sig, def.cant_open_doors) = (*b"CREA", true);
    f
}

fn caged(f: &Fixture) -> Sim<'_> {
    let mut s = sim(f, &[R_SB_NOTHING]);
    s.nav.set_in_place_doors(vec![fnv_nav::InPlaceDoor {
        door: M1,
        space: C,
        position: [10650.0, 10500.0, 0.0],
        rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        bounds: ([-4.0, -600.0, 0.0], [4.0, 600.0, 200.0]),
    }], |_| None);
    s.ai.apply_door_locks(&mut s.game, &mut s.nav);
    s
}

/// Counts the doors the AI has its mover open.
#[derive(Default)]
struct Opener(Vec<u32>);
impl fnv_ai::Mover for Opener {
    fn open(&mut self, _: FormId, door: u32) -> bool {
        self.0.push(door);
        true
    }
}

/// #10153, seen in the game: let go by its package to fight right before the shut gate, the
/// enemy on the other side, the behemoth had the gate opened by its chase. Here the way is
/// planned on the trigger's promise and its stop, where the path joins the navmesh, is
/// further from the feet than a door is asked from.
#[test]
fn let_go_to_fight_before_a_shut_gate_it_does_not_open_it() {
    const FRAME: f32 = 1.0 / 60.0;
    let f = cage();
    let mut s = caged(&f);
    s.game.extra.entry(FormId(M3)).or_default().destroyed = true;
    s.run(1.0);
    let foes = [(FormId::PLAYER_REF, 5.0, [10900.0, 10050.0, 0.0])];
    s.ai.agents.get_mut(&ME).unwrap().walker.feet = [10600.0, 9850.0, 0.0];
    let mut mover = Opener::default();
    fight_by(&mut s, &foes, true, 0.5, FRAME, &mut mover);
    assert!(s.events(R_SB_NOTHING).iter().any(|e| matches!(e, AiEvent::Close { .. })), "{:?}", s.events(R_SB_NOTHING));
    fight_by(&mut s, &foes, true, 30.0, FRAME, &mut mover);
    assert!(mover.0.is_empty() && s.feet(R_SB_NOTHING)[0] < 10650.0, "{:X?} {:?} {:?}", mover.0, s.feet(R_SB_NOTHING), s.events(R_SB_NOTHING));
    assert!(s.events(R_SB_NOTHING).iter().any(|e| matches!(e, AiEvent::DoorRefused { door } if door.0 == M1)), "turned back at it: {:?}", s.events(R_SB_NOTHING));
    // Someone else opens it: it goes through.
    s.game.set_ref_open(FormId(M1), true).unwrap();
    fight_by(&mut s, &foes, true, 15.0, 0.5, &mut mover);
    assert!(dist(s.feet(R_SB_NOTHING), foes[0].2) < 150.0, "{:?} {:?}", s.feet(R_SB_NOTHING), s.events(R_SB_NOTHING));
}

/// #10153, the fence's power off first and the generator destroyed later: a creature that
/// cannot open doors fights an enemy beyond its shut gate. The 2 s look finds no way while the
/// trigger before the gate would not open it, and finds one as soon as it would: the chase
/// takes the same rule as the packages do (docs/spec-notes/doors.md §5.5).
#[test]
fn a_caged_fighter_finds_its_way_once_the_trigger_would_open_the_gate() {
    use fnv_game::game::event;
    use fnv_script::vm::Value;
    let f = cage();
    let mut s = caged(&f);
    s.run(1.0);
    let foes = [(FormId::PLAYER_REF, 5.0, [10900.0, 10450.0, 0.0])];
    fight(&mut s, &foes, true, 20.0);
    assert_eq!((marks(&s), found_again(&s)), (1, 0), "{:?}", s.events(R_SB_NOTHING));
    assert!(s.feet(R_SB_NOTHING)[0] < 10650.0 && !s.game.world.get(FormId(M1)).unwrap().open);
    // The generator is gone: the next look finds the way, and it comes up to the gate.
    s.game.extra.entry(FormId(M3)).or_default().destroyed = true;
    fight(&mut s, &foes, true, 3.0);
    assert_eq!(found_again(&s), 1, "{:?}", s.events(R_SB_NOTHING));
    assert!(s.feet(R_SB_NOTHING)[0] < 10650.0, "the trigger has not opened it yet");
    // It walks into the trigger, which opens the gate.
    s.game.ref_event(FormId(M2), event::ON_TRIGGER_ENTER, Some(Value::Ref(R_SB_NOTHING)), Some(ME));
    fight(&mut s, &foes, true, 15.0);
    assert!(dist(s.feet(R_SB_NOTHING), foes[0].2) < 150.0, "{:?} {:?}", s.feet(R_SB_NOTHING), s.events(R_SB_NOTHING));
}
