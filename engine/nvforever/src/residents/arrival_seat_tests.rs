//! Whoever the AI has on its furniture already is drawn on it when the player arrives, not
//! walking up to it (#10399, #1208).
use super::*;
use crate::outfits::tests::{actor_forms, empty_world_data, game, placed_ref, OTHER};
use crate::world::Streamer;

const SEAT: u32 = 0x0000_0405;
const ROOM: FormId = FormId(0x200);
const ACTOR: FormId = FormId(0x401);
/// Where it sits (made up).
const AT_SEAT: [f32; 3] = [1000.0, 2000.0, 50.0];

/// A room the player comes into through a load door, with one actor on [`SEAT`] for the AI.
struct Scene {
    game: Game<'static>,
    residents: Residents,
    world: WorldData,
    nav: NavState,
    streamer: Streamer,
    drawn: bool,
}

impl Scene {
    /// The player's place has just changed; the room's cell is not settled yet.
    fn arriving() -> Scene {
        let forms = Box::leak(Box::new(actor_forms(vec![])));
        let mut refs = fnv_sim::RefTable::default();
        refs.refs.insert(ACTOR, fnv_sim::refs::PlacedRef { cell: Some(ROOM), pos: AT_SEAT, ..placed_ref(ACTOR.0, *b"ACHR") });
        let game = game(fnv_sim::World::new(forms, Box::leak(Box::new(refs)), Default::default()));
        let world = empty_world_data();
        let mut residents = Residents::build(&world, &[], Clock { hour: Some(20.0), days_passed: Some(1.0), rate: 0.0 }, 100.0, true).unwrap();
        residents.core.add_resident(ACTOR, OTHER.0, false, 1.0, AT_SEAT, "sitter".into(), false);
        residents.core.ai.add(&game, ACTOR).unwrap();
        residents.core.list[0].joined = true;
        let a = residents.core.ai.agents.get_mut(&ACTOR).unwrap();
        (a.using, a.activity) = (Some(FormId(SEAT)), Activity::There);
        assert_eq!(a.walker.space, Space::Interior(ROOM.0));
        residents.core.note(&game, None, &HashSet::new(), 0.0);
        residents.core.begin_trip(true);
        let nav = NavState::build(&world, None, &[], 100.0, false, false, false).unwrap();
        let streamer = Streamer {
            radius: 2, loaded: default(), fades: default(), fade_secs: 0.0,
            settled: false, arrival: None, per_frame: 1, spawning: default(), dying: default(),
            ahead: default(), hide: default(), interior: Some(ROOM.0), light_scale: 1.0, managed: default(),
            manage_actors: false, stats: default(), buffer: default(), centre: None,
            waiting: default(), model_overrides: default(), travels: 0, coop_areas: default(),
        };
        Scene { game, residents, world, nav, streamer, drawn: false }
    }

    /// A frame of `drive` for it: the arrival, its seat, then whether it is drawn.
    fn frame(&mut self) -> Option<SeatOrder> {
        let core = &mut self.residents.core;
        core.arrive(&mut self.game, &self.nav, &self.world, &self.streamer, None, None);
        let r = &mut core.list[0];
        let now = retry::Now { wants: r.wants, eligible: false, seconds: 0.1, changed: false };
        let (seat, order) = next_seat(r.seat, self.drawn, false, &now, false);
        r.seat = seat;
        let held = core.trip.as_ref().is_some_and(|t| t.looks_first(ACTOR, &core.ai.agents[&ACTOR]));
        self.drawn |= !held;
        order
    }
}

/// The room takes a few frames to load: nothing of the actor is seen until the arrival has
/// looked at it, and then it is put on its seat at once.
#[test]
fn someone_on_a_seat_already_is_drawn_on_it_however_long_the_room_loads() {
    let mut s = Scene::arriving();
    for _ in 0..3 {
        assert_eq!(s.frame(), None, "told to walk to its seat while the room loads");
    }
    assert!(!s.drawn, "drawn before the arrival looked at it");
    s.streamer.settled = true;
    let orders: Vec<_> = (0..3).filter_map(|_| s.frame()).collect();
    assert_eq!(orders, [SeatOrder::Sit(SEAT, true)]);
}

/// Those the arrival does not seat are drawn as before: one the player saw shortly before
/// the trip, one not on furniture, and anyone while the player is still in the place left.
#[test]
fn nobody_else_is_kept_from_being_drawn() {
    let mut s = Scene::arriving();
    let looks_first = |s: &Scene| s.residents.core.trip.as_ref().unwrap().looks_first(ACTOR, &s.residents.core.ai.agents[&ACTOR]);
    assert!(looks_first(&s));
    s.residents.core.trip.as_mut().unwrap().travelled = false;
    assert!(!looks_first(&s), "the player has not left yet");
    s.residents.core.begin_trip(true);
    s.residents.core.trip.as_mut().unwrap().before.insert(ACTOR);
    assert!(!looks_first(&s), "seen shortly before");
    s.residents.core.begin_trip(true);
    s.residents.core.ai.agents.get_mut(&ACTOR).unwrap().using = None;
    assert!(!looks_first(&s), "not on furniture");
}
