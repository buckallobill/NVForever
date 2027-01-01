//! Followers brought out of a door beside the player (#5860, #9224): synthetic rooms, the
//! player at the origin looking north, the follower put 160 units to the left.

use super::{Clock, Core, Residents};
use crate::outfits::tests::{actor_forms, empty_world_data, game, OTHER};
use fnv_game::Game;
use fnv_nav::record::{NavMeshRecord, Triangle};
use fnv_nav::{NavGraph, Space};
use fnv_sim::FormId;
use nvf_play::phys::cells::{PhysCell, Space as PhysSpace};
use nvf_play::phys::PhysState;

const CELL: u32 = 0x810;
/// Where the game puts the first follower: to the player's left at the door marker's
/// height, here 33 units over the ground as in the report of #9224.
const LEFT: [f32; 3] = [-160.0, 0.0, 33.0];

pub(super) type Box3 = ([f32; 3], [f32; 3]);
/// Ground whose top is at z 0.
pub(super) const GROUND: Box3 = ([0.0, 0.0, -10.0], [600.0, 600.0, 10.0]);

/// A flat navmesh at z 0, 1,200 units square, that knows nothing of what stands on it.
fn nav() -> NavGraph {
    let mesh = NavMeshRecord {
        form_id: 0x830,
        vertices: vec![[-600.0, -600.0, 0.0], [600.0, -600.0, 0.0], [600.0, 600.0, 0.0], [-600.0, 600.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1, -1, 1], flags: 0, cover: 0 }, Triangle { v: [0, 2, 3], edges: [0, -1, -1], flags: 0, cover: 0 }],
        ..Default::default()
    };
    NavGraph::assemble(&[(&mesh, Some(CELL), Some(Space::Interior(CELL)))])
}

/// The cell's collision with the player standing at the origin.
pub(super) fn phys(boxes: &[Box3]) -> PhysState {
    let mut phys = PhysState::default();
    phys.space = PhysSpace::Interior(CELL);
    phys.cells.insert(PhysCell::Interior(CELL), Default::default());
    for (i, (center, half)) in boxes.iter().enumerate() {
        assert!(phys.world.add_static_box(0x900 + i as u32, *center, *half));
    }
    phys.arrive_player([0.0, 0.0, 1.0]);
    phys
}

pub(super) struct Scene {
    pub(super) game: Game<'static>,
    pub(super) core: Core,
    nav: NavGraph,
    pub(super) follower: FormId,
}

/// The follower just brought along to `at`.
pub(super) fn scene(at: [f32; 3]) -> Scene {
    let forms = Box::leak(Box::new(actor_forms(vec![])));
    let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
    let mut game = game(fnv_sim::World::new(forms, refs, Default::default()));
    let cell = FormId(CELL);
    let follower = game.world.place(OTHER, Some(cell), at, [0.0; 3], 1).unwrap();
    game.set_actor_place(FormId::PLAYER_REF, Some(cell), [0.0, 0.0, 0.0], 0.0).unwrap();
    let mut residents = Residents::build(&empty_world_data(), &[], Clock { hour: Some(12.0), days_passed: Some(0.0), rate: 0.0 }, 100.0, true).unwrap();
    residents.core.ai.add(&game, follower).unwrap();
    game.teleported.insert(follower);
    game.brought_along.insert(follower);
    Scene { game, core: residents.core, nav: nav(), follower }
}

impl Scene {
    fn take(&mut self, phys: &mut PhysState) -> [f32; 3] {
        self.core.take_moved(&mut self.game, true, &self.nav, Some(phys));
        let at = self.game.world.peek(self.follower).unwrap().pos;
        assert_eq!(self.core.ai.agents[&self.follower].walker.feet, at, "the AI goes on from there");
        assert!(self.game.brought_along.is_empty() && self.game.teleported.is_empty());
        at
    }
}

/// `at` is on the ground with room for the follower, who can walk from there to beside the
/// player.
fn can_follow(phys: &mut PhysState, id: FormId, at: [f32; 3]) {
    assert!(at[2].abs() < 6.0, "on the navmesh, at its height: {at:?}");
    assert!(phys.add_npc(id.0, at));
    let feet = phys.npc_spot(id.0, at).unwrap_or_else(|e| panic!("room for its body at {at:?}: {e:?}"));
    assert!((feet[2] - at[2]).abs() < 6.0, "{feet:?}");
    // It walks towards the player until it is close (up to 700 units away).
    for _ in 0..420 {
        let b = phys.npcs.get_mut(&id.0).unwrap();
        let (dx, dy) = (-b.ch.feet[0], -b.ch.feet[1]);
        let left = dx.hypot(dy);
        if left < 60.0 {
            return;
        }
        let velocity = [100.0 * dx / left, 100.0 * dy / left];
        let mut ch = phys.npcs.remove(&id.0).unwrap();
        phys.world.move_character(&mut ch.ch, fnv_phys::CharacterInput { velocity, ..Default::default() });
        phys.npcs.insert(id.0, ch);
    }
    panic!("it never got to the player from {at:?}: {:?}", phys.npcs[&id.0].ch.feet);
}

/// #9224: the place beside a cliff's door is inside the rock, over a navmesh that runs on
/// under it.
#[test]
fn a_follower_is_not_put_in_the_rock_beside_a_cliffs_door() {
    let mut s = scene(LEFT);
    // The cliff to the left, from 60 units off the player.
    let mut p = phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0])]);
    let at = s.take(&mut p);
    assert!(at[0] > -60.0, "out of the rock: {at:?}");
    can_follow(&mut p, s.follower, at);
}

/// A place with room behind a wall is none: the follower could not walk after the player.
#[test]
fn a_follower_is_not_put_behind_a_wall() {
    let mut s = scene(LEFT);
    let mut p = phys(&[GROUND, ([-80.0, 0.0, 100.0], [2.0, 600.0, 100.0])]);
    let at = s.take(&mut p);
    assert!(at[0] > -78.0, "on the player's side: {at:?}");
    can_follow(&mut p, s.follower, at);
}

/// In the open the follower keeps its place beside the player, on the ground.
#[test]
fn a_follower_in_the_open_is_put_on_the_ground_where_it_was() {
    let mut s = scene(LEFT);
    let mut p = phys(&[GROUND]);
    let at = s.take(&mut p);
    assert_eq!([at[0], at[1]], [LEFT[0], LEFT[1]]);
    can_follow(&mut p, s.follower, at);
}

/// The game moves the player before the physics has loaded the far side: the follower is
/// tried once it has.
#[test]
fn a_followers_body_is_tried_once_the_place_is_loaded() {
    let mut s = scene(LEFT);
    let mut before = PhysState::default();
    before.space = PhysSpace::Interior(0x999);
    assert_eq!(s.take(&mut before), LEFT, "nothing is known of the place yet");
    let mut p = phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0])]);
    let at = s.take(&mut p);
    can_follow(&mut p, s.follower, at);
    // Only once.
    assert_eq!(s.take(&mut p), at);
    // One that has gone elsewhere meanwhile is left there.
    let mut s = scene(LEFT);
    s.take(&mut before);
    let away = [-260.0, 0.0, 0.0];
    s.game.world.get(s.follower).unwrap().pos = away;
    s.game.teleported.insert(s.follower);
    assert_eq!(s.take(&mut phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0])])), away);
}

/// With no room anywhere it is on the navmesh, not over it.
#[test]
fn a_follower_with_no_room_anywhere_is_put_on_the_navmesh() {
    let mut s = scene(LEFT);
    let mut p = phys(&[GROUND, ([0.0, 0.0, 200.0], [500.0, 500.0, 195.0])]);
    assert_eq!(s.take(&mut p), [LEFT[0], LEFT[1], 0.0]);
}

/// Two followers do not take the same place, and one off the navmesh is still moved onto
/// it with no physics at all (#5860).
#[test]
fn followers_keep_apart_and_come_onto_the_navmesh_without_physics() {
    let mut s = scene(LEFT);
    let second = s.game.world.place(OTHER, Some(FormId(CELL)), [160.0, 0.0, 33.0], [0.0; 3], 1).unwrap();
    s.core.ai.add(&s.game, second).unwrap();
    s.game.teleported.insert(second);
    s.game.brought_along.insert(second);
    // Rock on both sides: both have to go somewhere else.
    let mut p = phys(&[GROUND, ([-260.0, 0.0, 150.0], [200.0, 600.0, 200.0]), ([260.0, 0.0, 150.0], [200.0, 600.0, 200.0])]);
    let a = s.take(&mut p);
    let b = s.game.world.peek(second).unwrap().pos;
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) >= 64.0, "{a:?} {b:?}");
    let mut s = scene([-700.0, 0.0, 0.0]);
    s.core.take_moved(&mut s.game, true, &s.nav, None);
    assert_eq!(s.game.world.peek(s.follower).unwrap().pos, [-160.0, 0.0, 0.0]);
}

/// #10058: a map marker far over the ground. The follower is put at the marker's height,
/// the player drops to the ground and the follower with it.
#[test]
fn a_follower_brought_to_a_marker_in_the_air_is_put_on_the_ground() {
    for up in [76.0, 120.0, 200.0] {
        let mut s = scene([LEFT[0], LEFT[1], up]);
        s.game.set_actor_place(FormId::PLAYER_REF, Some(FormId(CELL)), [0.0, 0.0, up], 0.0).unwrap();
        // The game moves them before the collision there is loaded.
        let mut before = PhysState::default();
        before.space = PhysSpace::Interior(0x999);
        s.take(&mut before);
        // The player may still be counted at the marker's height once it is.
        let mut p = phys(&[GROUND]);
        let at = s.take(&mut p);
        assert_eq!([at[0], at[1]], [LEFT[0], LEFT[1]], "{up} up");
        can_follow(&mut p, s.follower, at);
    }
}

/// #10013: a door in a cliff whose way out has no navmesh for its first 300 units, rock on
/// both sides. The follower is put on the navmesh down the way.
#[test]
fn a_follower_is_put_down_the_way_out_of_a_door_off_the_navmesh() {
    let mut s = scene(LEFT);
    let mesh = NavMeshRecord {
        form_id: 0x830,
        vertices: vec![[-300.0, 300.0, 0.0], [300.0, 300.0, 0.0], [300.0, 600.0, 0.0], [-300.0, 600.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1, -1, 1], flags: 0, cover: 0 }, Triangle { v: [0, 2, 3], edges: [0, -1, -1], flags: 0, cover: 0 }],
        ..Default::default()
    };
    s.nav = NavGraph::assemble(&[(&mesh, Some(CELL), Some(Space::Interior(CELL)))]);
    let second = s.game.world.place(OTHER, Some(FormId(CELL)), [160.0, 0.0, 33.0], [0.0; 3], 1).unwrap();
    s.core.ai.add(&s.game, second).unwrap();
    s.game.teleported.insert(second);
    s.game.brought_along.insert(second);
    let mut p = phys(&[GROUND, ([-260.0, -200.0, 150.0], [200.0, 450.0, 200.0]), ([260.0, -200.0, 150.0], [200.0, 450.0, 200.0])]);
    let a = s.take(&mut p);
    let b = s.game.world.peek(second).unwrap().pos;
    for (id, at) in [(s.follower, a), (second, b)] {
        assert!(at[1] > 300.0 && at[0].abs() < 300.0, "on the navmesh: {at:?}");
        can_follow(&mut p, id, at);
    }
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) >= 64.0, "{a:?} {b:?}");
}

/// The player on a floor with no navmesh, over one that has: the follower stays on the
/// player's floor.
#[test]
fn a_follower_is_not_put_on_the_floor_below_the_players() {
    let mut s = scene([LEFT[0], LEFT[1], 200.0]);
    s.game.set_actor_place(FormId::PLAYER_REF, Some(FormId(CELL)), [0.0, 0.0, 200.0], 0.0).unwrap();
    let mut p = phys(&[GROUND, ([0.0, 0.0, 190.0], [400.0, 400.0, 10.0])]);
    let at = s.take(&mut p);
    assert!((at[2] - 200.0).abs() < 6.0, "on the player's floor: {at:?}");
}

/// The nearest navmesh is behind a wall: the follower stays with the player.
#[test]
fn a_follower_is_not_put_on_a_navmesh_behind_a_wall() {
    let mut s = scene([LEFT[0], LEFT[1], 0.0]);
    let mesh = NavMeshRecord {
        form_id: 0x830,
        vertices: vec![[-300.0, 300.0, 0.0], [300.0, 300.0, 0.0], [300.0, 600.0, 0.0], [-300.0, 600.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1, -1, 1], flags: 0, cover: 0 }, Triangle { v: [0, 2, 3], edges: [0, -1, -1], flags: 0, cover: 0 }],
        ..Default::default()
    };
    s.nav = NavGraph::assemble(&[(&mesh, Some(CELL), Some(Space::Interior(CELL)))]);
    let mut p = phys(&[GROUND, ([0.0, 250.0, 100.0], [600.0, 4.0, 100.0])]);
    let at = s.take(&mut p);
    assert!(at[1] < 246.0, "on the player's side: {at:?}");
}

/// No room beside the player either: the player's own spot, not the floor below.
#[test]
fn a_follower_with_no_room_on_the_players_floor_goes_to_the_players_spot() {
    let mut s = scene([LEFT[0], LEFT[1], 200.0]);
    s.game.set_actor_place(FormId::PLAYER_REF, Some(FormId(CELL)), [0.0, 0.0, 200.0], 0.0).unwrap();
    // A pillar's top.
    let mut p = phys(&[GROUND, ([0.0, 0.0, 100.0], [20.0, 20.0, 100.0])]);
    let at = s.take(&mut p);
    assert!([at[0], at[1]] == [0.0, 0.0] && (at[2] - 200.0).abs() < 6.0, "{at:?}");
}

/// #10013: one further off the navmesh than a path can start is cut off, once the player
/// is on it; one nearer walks back by itself.
#[test]
fn an_actor_far_off_the_navmesh_is_cut_off_from_a_player_on_it() {
    let nav = nav();
    let player = |x: f32| fnv_nav::Place { space: Space::Interior(CELL), pos: [x, 0.0, 0.0] };
    assert!(super::cut_off(&nav, player(0.0), [-1200.0, 0.0, 0.0]));
    assert!(!super::cut_off(&nav, player(0.0), [-1000.0, 0.0, 0.0]), "near enough to walk");
    assert!(!super::cut_off(&nav, player(1200.0), [-1200.0, 0.0, 0.0]), "the player is off it too");
}

/// With no navmesh anywhere near, a follower is left where the game put it.
#[test]
fn a_follower_with_no_navmesh_near_is_left_beside_the_player() {
    let mut s = scene(LEFT);
    s.nav = NavGraph::assemble(&[]);
    assert_eq!(s.take(&mut phys(&[GROUND])), LEFT);
}

/// A code mod's rig let an actor stand up away from where it fell (`Residents::move_walker`):
/// the game has it there too, and its package goes on, or begins afresh on another level.
#[test]
fn an_actor_stood_up_by_its_body_goes_on_from_there() {
    for (z, afresh) in [(LEFT[2] - 20.0, false), (LEFT[2] - 200.0, true)] {
        let mut s = scene(LEFT);
        let to = [120.0, 200.0, z];
        let a = s.core.ai.agents.get_mut(&s.follower).unwrap();
        a.walker.feet = to;
        a.activity = fnv_ai::Activity::Travelling;
        s.core.stood_up.push(s.follower);
        s.core.go_on_from_body(&mut s.game);
        let state = s.game.world.peek(s.follower).unwrap();
        assert_eq!((state.pos, state.cell), (to, Some(FormId(CELL))));
        let a = &s.core.ai.agents[&s.follower];
        assert_eq!((a.walker.feet, a.activity == fnv_ai::Activity::None), (to, afresh));
        assert!(s.core.stood_up.is_empty());
    }
}

/// #10995: a restrained one, which its AI does not walk, stays where it stood up too.
#[test]
fn a_restrained_actor_stays_where_it_stood_up() {
    let mut s = scene(LEFT);
    s.game.extra.entry(s.follower).or_default().restrained = true;
    let to = [120.0, 200.0, LEFT[2]];
    s.core.ai.agents.get_mut(&s.follower).unwrap().walker.feet = to;
    s.core.stood_up.push(s.follower);
    s.core.go_on_from_body(&mut s.game);
    for _ in 0..60 {
        s.core.ai.update(&mut s.game, &s.nav, 0.1);
    }
    assert_eq!(s.core.ai.agents[&s.follower].walker.feet, to);
    assert_eq!(s.game.world.peek(s.follower).unwrap().pos, to);
}

/// One a code mod's rig has off its feet does not walk, whatever its AI wants; one held by
/// a rig but on its feet does.
#[test]
fn only_a_limp_actor_stands_still_for_a_rig() {
    let mut s = scene(LEFT);
    assert!(!s.core.who_stands(&s.game).contains(&s.follower.0));
    s.core.limp.insert(s.follower.0);
    assert!(s.core.who_stands(&s.game).contains(&s.follower.0));
}
