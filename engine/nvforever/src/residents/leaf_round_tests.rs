//! Actors and open leaves (#9287): a fence along y = 0 with a gate in it, walked across by
//! the residents' own mover over the real character controller. The navmesh is one flat
//! sheet that knows neither fence nor gate, as the game's knows no open leaf.

use super::super::{PhysMover, SkipRefusals};
use super::*;
use fnv_ai::Mover;
use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_nav::path::{DoorStop, Leg};
use fnv_nav::record::{NavMeshRecord, Triangle};
use fnv_nav::{Path, WalkEvent};
use fnv_phys::RefPose;
use fnv_sim::FormId;
use nvf_play::doors::DoorTiming;
use nvf_play::phys::cells::{PhysCell, Space as PhysSpace};
use std::collections::HashSet;

const CELL: u32 = 0x810;
const SPACE: Space = Space::Interior(CELL);
const GATE: u32 = 0xD00;
const NPC: FormId = FormId(0x811);
const DT: f32 = 1.0 / 60.0;

type Box3 = ([f32; 3], [f32; 3]);
const GROUND: Box3 = ([0.0, 0.0, -10.0], [800.0, 800.0, 10.0]);
/// The fence each side of the opening, x -200 to 0.
const FENCE: [Box3; 2] = [([-500.0, 0.0, 60.0], [300.0, 4.0, 60.0]), ([300.0, 0.0, 60.0], [300.0, 4.0, 60.0])];
/// The gate's leaf, 190 long, hinged at the origin and swung open to the north.
const OPEN_NORTH: Box3 = ([-4.0, 101.0, 60.0], [4.0, 95.0, 60.0]);

struct Yard {
    phys: PhysState,
    doors: Doors,
    nav: NavGraph,
    walker: Walker,
    unstuck: HashMap<u32, Unstuck>,
    rounds: LeafRounds,
    refusals: SkipRefusals,
    leaps: HashMap<u32, super::super::Leap>,
    /// Creatures that only wander (`PhysMover::wandering`).
    wandering: HashSet<u32>,
    wander_ends: HashMap<u32, [f32; 3]>,
    /// Who stands still (`PhysMover::held`).
    held: HashSet<u32>,
    now: f32,
    /// Seconds a frame, and a physics step.
    dt: f32,
}

/// What a walk did.
#[derive(Debug)]
struct Walked {
    arrived: bool,
    /// The furthest its feet went in one frame.
    jump: f32,
    /// Where it crossed the fence's line.
    crossed: Vec<f32>,
    /// The longest it stood about in one place, seconds.
    stood: f32,
    seconds: f32,
    /// How far it walked in all.
    length: f32,
}

fn leaf((center, half): Box3) -> (RefPose, CollisionObject) {
    let object = CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Keyframed,
        layer: fnv_phys::layers::STATIC,
        mass: 0.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents: half }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    (RefPose { form_id: GATE, position: center, rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, object)
}

/// The actor at the first of `points`, its path along the rest; `stop`: it opens the gate
/// at that point of it.
fn yard(solid: &[Box3], gate: Option<Box3>, points: &[[f32; 3]], stop: Option<usize>) -> Yard {
    let mut phys = PhysState::default();
    phys.space = PhysSpace::Interior(CELL);
    phys.cells.insert(PhysCell::Interior(CELL), Default::default());
    for (i, (center, half)) in std::iter::once(&GROUND).chain(solid).enumerate() {
        assert!(phys.world.add_static_box(0x900 + i as u32, *center, *half));
    }
    let mut doors = Doors::default();
    if let Some(gate) = gate {
        let (pose, object) = leaf(gate);
        phys.world.add_ref(&pose, &[object]);
        doors.register(GATE, true, DoorTiming::new((0.0, 1.0, &[]), (0.0, 1.0, &[])));
    }
    let mesh = NavMeshRecord {
        form_id: 0x830,
        vertices: vec![[-800.0, -800.0, 0.0], [800.0, -800.0, 0.0], [800.0, 800.0, 0.0], [-800.0, 800.0, 0.0]],
        triangles: vec![Triangle { v: [0, 1, 2], edges: [-1, -1, 1], flags: 0, cover: 0 }, Triangle { v: [0, 2, 3], edges: [0, -1, -1], flags: 0, cover: 0 }],
        ..Default::default()
    };
    let nav = NavGraph::assemble(&[(&mesh, Some(CELL), Some(SPACE))]);
    let door_stops = stop.map(|point| DoorStop { door: GATE, point }).into_iter().collect();
    let leg = Leg { space: SPACE, points: points.to_vec(), corridor: Vec::new(), door: None, door_stops, hops: Vec::new() };
    let way = [points[1][0] - points[0][0], points[1][1] - points[0][1]];
    let mut walker = Walker::new(SPACE, points[0], fnv_nav::follow::heading_of(way), 100.0);
    walker.follower = Some(Follower::new(Path { legs: vec![leg], length: 0.0, expanded: 0, start_snap: 0.0, goal_snap: 0.0 }));
    Yard { phys, doors, nav, walker, unstuck: HashMap::new(), rounds: Default::default(), refusals: Default::default(), leaps: HashMap::new(), wandering: HashSet::new(), wander_ends: HashMap::new(), held: HashSet::new(), now: 0.0, dt: DT }
}

impl Yard {
    fn frame(&mut self) -> Option<WalkEvent> {
        let (mut skip_until, mut hopped, mut barred, mut stats, mut coasting) = (HashMap::new(), HashMap::new(), HashMap::new(), [0; 6], HashMap::new());
        let (searching, creatures, fighting) = (HashSet::new(), HashSet::new(), HashMap::new());
        let mut mover = PhysMover {
            doors: &mut self.doors,
            phys: Some(&mut self.phys),
            unstuck: &mut self.unstuck,
            skip_until: &mut skip_until,
            hopped: &mut hopped,
            leaps: &mut self.leaps,
            barred: &mut barred,
            now: self.now,
            stats: &mut stats,
            held: &self.held,
            staggered: &HashMap::new(),
            refusals: &mut self.refusals,
            rounds: &mut self.rounds,
            coasting: &mut coasting,
            fighting: &fighting,
            searching: &searching,
            creatures_fighting: &creatures,
            wandering: &self.wandering,
            wander_ends: &mut self.wander_ends,
        };
        let event = mover.walk(NPC, &mut self.walker, &self.nav, self.dt);
        self.now += self.dt;
        if let Some(mut b) = self.phys.npcs.remove(&NPC.0) {
            b.prev_feet = b.ch.feet;
            self.phys.world.move_character(&mut b.ch, fnv_phys::CharacterInput { velocity: b.velocity, jump: std::mem::take(&mut b.jump), ..Default::default() });
            self.phys.npcs.insert(NPC.0, b);
        }
        event
    }

    /// Walk until the path's last stretch (the navmesh walker's), at most `seconds`.
    fn walk(&mut self, seconds: f32) -> Walked {
        let mut w = Walked { arrived: false, jump: 0.0, crossed: Vec::new(), stood: 0.0, seconds: 0.0, length: 0.0 };
        let mut at = self.walker.feet;
        let (mut mark, mut since) = (at, 0.0);
        while w.seconds < seconds {
            let event = self.frame();
            w.seconds += DT;
            let feet = self.phys.npcs.get(&NPC.0).map_or(self.walker.feet, |b| b.ch.feet);
            let d = flat(at, feet);
            w.jump = w.jump.max(d);
            w.length += d;
            if (at[1] > 0.0) != (feet[1] > 0.0) {
                w.crossed.push(feet[0]);
            }
            at = feet;
            since += DT;
            if flat(mark, at) > 20.0 {
                (mark, since) = (at, 0.0);
            }
            w.stood = w.stood.max(since);
            if event.is_none() || event == Some(WalkEvent::Arrived) {
                w.arrived = true;
                break;
            }
        }
        w
    }
}

/// The report: the actor stands between the open leaf and the fence beside the hinge, its
/// path running on through the fence.
#[test]
fn an_actor_beside_the_open_leaf_walks_round_it_and_through_the_opening() {
    let way = [[30.0, 60.0, 0.0], [20.0, 30.0, 0.0], [3.0, -116.0, 0.0], [3.0, -500.0, 0.0]];
    let mut y = yard(&FENCE, Some(OPEN_NORTH), &way, None);
    let w = y.walk(30.0);
    assert!(w.arrived, "{w:?}");
    assert!(w.jump < 5.0, "never put past anything: {w:?}");
    assert_eq!(w.crossed.len(), 1, "{w:?}");
    assert!((-200.0..0.0).contains(&w.crossed[0]), "through the opening: {w:?}");
    assert!(w.stood < 2.0, "not stuck beside it: {w:?}");
}

/// The leaf has swung across the way of the actor that opened the gate: it goes round it at
/// once, not after it has stood against it.
#[test]
fn an_actor_goes_round_the_leaf_it_opened_across_its_way() {
    // It opens the gate from the hinge's side, and the leaf comes to rest between it and
    // the opening.
    let way = [[150.0, 200.0, 0.0], [100.0, 120.0, 0.0], [-100.0, 20.0, 0.0], [-100.0, -500.0, 0.0]];
    let mut y = yard(&FENCE, Some(OPEN_NORTH), &way, Some(1));
    let w = y.walk(30.0);
    assert!(w.arrived && w.jump < 5.0, "{w:?}");
    assert!(w.crossed.len() == 1 && (-200.0..0.0).contains(&w.crossed[0]), "{w:?}");
    assert!(w.stood < 0.8, "it does not stop at the leaf: {w:?}");
}

/// Follow packages plan a new path from where the actor is every half second: it goes on
/// round the leaf all the same.
#[test]
fn a_new_path_every_half_second_does_not_end_the_walk_round() {
    let way = [[20.0, 30.0, 0.0], [3.0, -500.0, 0.0]];
    let mut y = yard(&FENCE, Some(OPEN_NORTH), &way, None);
    let mut crossed = false;
    let mut at = way[0];
    for i in 0..1800 {
        if i % 30 == 29 {
            let feet = y.walker.feet;
            let f = y.walker.follower.as_mut().unwrap();
            (f.next, f.path.legs[0].points) = (1, vec![feet, way[1]]);
        }
        y.frame();
        let Some(b) = y.phys.npcs.get(&NPC.0) else { break };
        assert!(flat(at, b.ch.feet) < 5.0, "put past the leaf from {at:?} to {:?}", b.ch.feet);
        crossed |= at[1] > 0.0 && b.ch.feet[1] <= 0.0 && (-200.0..0.0).contains(&b.ch.feet[0]);
        at = b.ch.feet;
    }
    assert!(crossed && at[1] < -400.0, "{at:?}");
}

/// A gate whose open leaf is clear of the way is walked through as before, straight.
#[test]
fn an_open_gate_clear_of_the_way_is_walked_straight_through() {
    let way = [[-100.0, 400.0, 0.0], [-100.0, 200.0, 0.0], [-100.0, -60.0, 0.0], [-100.0, -400.0, 0.0]];
    let mut y = yard(&FENCE, Some(OPEN_NORTH), &way, Some(1));
    let w = y.walk(30.0);
    assert!(w.arrived && w.jump < 5.0 && w.stood < 0.8, "{w:?}");
    assert!((w.length - (800.0 - super::super::LAST_STRETCH)).abs() < 12.0, "no way round anything: {w:?}");
    assert!(y.rounds.walks.is_empty());
}

/// #10153: one that opens no doors (`Walker::only_open`) is held at the shut gate on its way,
/// which stays shut, however its way was planned; one standing open it goes through.
#[test]
fn one_that_opens_no_doors_is_held_at_a_shut_gate() {
    let way = [[-100.0, 400.0, 0.0], [-100.0, 200.0, 0.0], [-100.0, -60.0, 0.0], [-100.0, -400.0, 0.0]];
    for (only_open, opens) in [(None, true), (Some(Vec::new()), false), (Some(vec![GATE]), true)] {
        let mut y = yard(&FENCE, Some(OPEN_NORTH), &way, Some(1));
        y.doors = Doors::default();
        y.doors.register(GATE, false, DoorTiming::new((0.0, 1.0, &[]), (0.0, 1.0, &[])));
        y.walker.only_open = only_open.clone();
        let last = (0..600).fold(None, |_, _| y.frame());
        let started = y.doors.get(GATE).unwrap().motion.pose().0;
        assert_eq!((started, last), (opens, Some(WalkEvent::WaitingForDoor(GATE))), "{only_open:?}");
        assert!(y.walker.feet[1] > 150.0, "{only_open:?} at {:?}", y.walker.feet);
    }
}

/// An actor truly stuck is still moved on past what blocks it: at a fence with no gate, and
/// beside an open leaf whose opening is blocked.
#[test]
fn an_actor_with_no_way_round_is_still_moved_on() {
    let way = [[20.0, 60.0, 0.0], [3.0, -500.0, 0.0]];
    let whole: Box3 = ([0.0, 0.0, 60.0], [800.0, 4.0, 60.0]);
    for gate in [None, Some(OPEN_NORTH)] {
        let mut y = yard(&[whole], gate, &way, None);
        let w = y.walk(30.0);
        assert!(w.arrived && w.jump > 30.0, "gate {}: {w:?}", gate.is_some());
    }
}

/// Another actor in the opening is no leaf: nothing is planned round it, and it is left to
/// the detours.
#[test]
fn another_actor_in_the_way_is_not_gone_round_as_a_leaf() {
    let way = [[-100.0, 90.0, 0.0], [-100.0, -400.0, 0.0]];
    let mut y = yard(&FENCE, Some(OPEN_NORTH), &way, None);
    assert!(y.phys.add_npc(0x999, [-100.0, 10.0, 0.0]));
    for _ in 0..150 {
        y.frame();
        assert!(y.rounds.walks.is_empty());
    }
}

/// #9290: a roof 140 over the end of the way lets the character under and not the body of a
/// creature drawn 150 tall. Wandering there, its walk ends before the last stretch, which
/// the navmesh walker would take it along; any other walk, and a body with room, goes on.
#[test]
fn a_creature_does_not_wander_in_where_its_body_has_no_room() {
    let way = [[0.0, 300.0, 0.0], [0.0, -300.0, 0.0]];
    let roof = |under: f32| -> Box3 { ([0.0, -400.0, under + 20.0], [300.0, 150.0, 20.0]) };
    for (under, height, wanders, refused) in [(140.0, 150.0, true, true), (140.0, 150.0, false, false), (140.0, 120.0, true, false), (170.0, 150.0, true, false)] {
        let mut y = yard(&[roof(under)], None, &way, None);
        y.phys.actor_heights.insert(NPC.0, height);
        y.wandering.extend(wanders.then_some(NPC.0));
        let end = (0..1200).find_map(|_| Some(y.frame()).filter(|e| matches!(e, None | Some(WalkEvent::Arrived))));
        let case = format!("roof {under}, body {height}, wanders {wanders}: {end:?} at {:?}", y.walker.feet);
        // `None`: handed to the navmesh walker for the last stretch.
        assert_eq!(end, Some(refused.then_some(WalkEvent::Arrived)), "{case}");
        assert!((flat(y.walker.feet, way[1]) - super::super::LAST_STRETCH).abs() < 5.0, "{case}");
        assert_eq!(y.walker.follower.is_none(), refused, "{case}");
    }
}

/// #9931: a creature held up by a cabinet on its way to a spot it only wanders to ends its
/// walk in front of it, and is not put past it or left to the navmesh walker, which would
/// take it through. Held up there again it is moved on, as any other actor is at once.
#[test]
fn a_creature_held_up_as_it_wanders_ends_its_walk_there() {
    let way = [[0.0, 200.0, 0.0], [0.0, -300.0, 0.0]];
    let cabinet: Box3 = ([0.0, 0.0, 60.0], [800.0, 20.0, 60.0]);
    for wanders in [true, false] {
        let mut y = yard(&[cabinet], None, &way, None);
        y.wandering.extend(wanders.then_some(NPC.0));
        let w = y.walk(30.0);
        let feet = y.walker.feet;
        assert!(w.arrived, "{wanders}: {w:?}");
        assert_eq!(w.jump > 30.0, !wanders, "{wanders}: {w:?}");
        assert_eq!(feet[1] > 20.0, wanders, "{wanders}: ends at {feet:?}");
        if wanders {
            assert!(y.walker.follower.is_none(), "over, not handed to the navmesh walker");
            // Its next spot is beyond the cabinet too.
            let leg = Leg { space: SPACE, points: vec![feet, way[1]], corridor: Vec::new(), door: None, door_stops: Vec::new(), hops: Vec::new() };
            y.walker.follower = Some(Follower::new(Path { legs: vec![leg], length: 0.0, expanded: 0, start_snap: 0.0, goal_snap: 0.0 }));
            let again = y.walk(30.0);
            assert!(again.jump > 30.0 && y.walker.feet[1] < -20.0, "boxed in, it is moved on: {again:?}");
        }
    }
}

/// #10285: an actor wedged in a nook its navmesh knows nothing of, with a way out only behind
/// it on its right. Its first three detours do not free it and the fourth does, after more
/// than 5 s and before the stuck rule moves it on: of all that only `walk_stall` tells.
#[test]
fn a_stand_only_the_last_detour_ends_is_told_with_what_blocks_it() {
    use super::super::walk_stall::{ahead, Doing, Stalls, Tell};
    let way = [[0.0, 40.0, 0.0], [0.0, -400.0, 0.0]];
    // It walks south: a wall ahead, a long one on its left (east), a stub on its right.
    let nook: [Box3; 3] = [([27.5, 0.0, 60.0], [72.5, 10.0, 60.0]), ([40.0, 70.0, 60.0], [10.0, 60.0, 60.0]), ([-37.5, 17.5, 60.0], [7.5, 8.5, 60.0])];
    let mut y = yard(&nook, None, &way, None);
    y.walker.speed = 350.0;
    // The stuck rule alone: no walk round is looked for.
    y.rounds.wait.insert(NPC.0, f32::INFINITY);
    let (mut stalls, mut told, mut jump) = (Stalls::default(), Vec::new(), 0.0f32);
    for _ in 0..480 {
        let was = y.walker.feet;
        y.frame();
        jump = jump.max((y.walker.feet[0] - was[0]).hypot(y.walker.feet[1] - was[1]));
        let detours = y.unstuck.get(&NPC.0).map_or(0, |u| u.detours);
        let doing = Doing::of(NPC.0, &y.walker, None, false, Some(&y.phys));
        if let Some(t) = stalls.step(NPC.0, y.walker.feet, doing, detours, DT) {
            let why = y.walker.follower.as_ref().and_then(|f| ahead(&mut y.phys, NPC.0, f, |id| format!("name of {id}")));
            told.push((t, why));
        }
    }
    let [(Tell::Stands(stood), Some(why)), (Tell::GoesOn(_, on), _)] = &told[..] else { panic!("{told:?}") };
    assert!(stood.detours == 3 && stood.cause(Some(why)).contains("asked to walk at 350 units/s"), "{stood:?}");
    assert!(why.starts_with("blocked by 00000901 (name of "), "{why}");
    assert!(on.detours == 4 && on.seconds < 7.0, "{on:?}");
    assert!(jump < 30.0 && y.walker.feet[1] < -50.0, "walked out, not moved: {jump}, {:?}", y.walker.feet);
}

/// #10285: the arm of a street light too low for the body, over level ground and over a
/// slope, and a pole alone, straight in a runner's way: it is past them in well under a
/// second more than its way takes, by a walk and not by the stuck rule. Under an arm with
/// room it runs on straight.
#[test]
fn a_runner_goes_round_a_low_arm_or_a_pole_at_once() {
    let way = [[0.0, 260.0, 0.0], [0.0, -500.0, 0.0]];
    let pole: Box3 = ([0.0, 0.0, 100.0], [6.0, 6.0, 100.0]);
    // The post stands 60 to the side; the arm reaches from it over the way.
    let light = |under: f32, deep: f32| -> [Box3; 2] { [([60.0, 0.0, 100.0], [6.0, 6.0, 100.0]), ([15.0, 0.0, under + 5.0], [45.0, deep, 5.0])] };
    // A mound across the way, 30 high at its crest, there: under the arm, or before it so that
    // the actor comes down its side and jams its head, with no room to either side of it.
    let cases = [
        ("pole", vec![pole], None, true),
        ("arm", light(118.0, 5.0).to_vec(), None, true),
        ("arm over a crest", light(118.0, 5.0).to_vec(), Some(0.0), true),
        ("arm down a slope", light(137.0, 5.0).to_vec(), Some(50.0), true),
        ("wide arm down a slope", light(137.0, 12.0).to_vec(), Some(50.0), true),
        ("wide arm up a slope", light(141.0, 12.0).to_vec(), Some(-50.0), true),
        ("high arm", light(150.0, 5.0).to_vec(), None, false),
    ];
    let mut wrong = Vec::new();
    for (what, solid, crest, round) in cases {
        for speed in [100.0, 350.0] {
            let mut y = yard(&solid, None, &way, None);
            if let Some(y0) = crest {
                let v = [[-300.0, y0, 30.0], [300.0, y0, 30.0], [300.0, y0 + 100.0, 0.0], [-300.0, y0 + 100.0, 0.0], [-300.0, y0 - 100.0, 0.0], [300.0, y0 - 100.0, 0.0]];
                assert!(y.phys.world.add_static_trimesh(0x980, &v, &[[0, 1, 2], [0, 2, 3], [4, 5, 1], [4, 1, 0]]));
            }
            y.walker.speed = speed;
            let (mut went, mut most) = (false, 0);
            let (mut at, mut jump, mut t) = (y.walker.feet, 0.0f32, 0.0);
            while y.walker.feet[1] > -150.0 && t < 20.0 {
                y.frame();
                t += DT;
                went |= y.rounds.walks.values().any(|r| r.door.is_none());
                most = most.max(y.unstuck.get(&NPC.0).map_or(0, |u| u.detours));
                jump = jump.max(flat(at, y.walker.feet));
                at = y.walker.feet;
            }
            let more = t - 410.0 / speed;
            println!("{what} at {speed}: {more:.2} s more, went round {went}, {most} detours, jump {jump:.1}, at {at:?}");
            // Under an arm it has to step back first.
            let limit = if what == "pole" { 0.8 } else { 1.0 } * if speed > 200.0 { 1.0 } else { 2.0 };
            if (went, most) != (round, 0) || jump >= 12.0 || more >= limit {
                wrong.push(format!("{what} at {speed}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The same for another actor in its way, a shut door and a free way.
#[test]
fn what_is_ahead_is_told_apart() {
    use super::super::walk_stall::{ahead, Doing};
    let way = [[-100.0, 90.0, 0.0], [-100.0, -400.0, 0.0]];
    let said = |y: &mut Yard| ahead(&mut y.phys, NPC.0, y.walker.follower.as_ref().unwrap(), |id| format!("name of {id}")).unwrap();
    let mut y = yard(&FENCE, None, &way, None);
    y.frame();
    assert_eq!(said(&mut y), "nothing solid ahead of it");
    assert!(y.phys.add_npc(0x999, [-100.0, 10.0, 0.0]));
    for _ in 0..50 {
        y.frame();
    }
    assert!(said(&mut y).starts_with("blocked by actor 00000999 ("), "{}", said(&mut y));
    assert!(matches!(Doing::of(NPC.0, &y.walker, None, false, Some(&y.phys)), Doing::Walks(v) if (v - 100.0).abs() < 1.0));
    assert_eq!(Doing::of(NPC.0, &y.walker, Some(GATE), false, Some(&y.phys)), Doing::Door(GATE));
}

/// #9899: an item on a rock out of reach from the ground, the path's end under it. The
/// actor climbs the rock's two steps on its way and never comes off its side, whatever the
/// frame its feet reach the rock in; an item it can reach from its way is no reason to
/// climb (#5683).
#[test]
fn an_actor_climbs_to_an_item_out_of_reach_without_coming_off_sideways() {
    // Two steps, 58 and 116 high: each within one jump (61.6 and the step it climbs).
    let rock: [Box3; 2] = [([0.0, -60.0, 29.0], [70.0, 60.0, 29.0]), ([0.0, -80.0, 58.0], [70.0, 40.0, 58.0])];
    for start in [120.0, 121.3, 122.6, 123.9, 125.2] {
        for (item, climbs) in [(140.0, true), (60.0, false)] {
            let way = [[0.0, start, 0.0], [0.0, -80.0, 0.0]];
            let mut y = yard(&rock, None, &way, None);
            y.walker.speed = 300.0;
            y.walker.reach_for = Some([0.0, -80.0, item]);
            let (mut top, mut aside): (f32, f32) = (0.0, 0.0);
            // Both steps take about two seconds, some hops falling short; the one that is not
            // to climb is watched until the stuck rule comes in.
            for _ in 0..(if climbs { 180 } else { 70 }) {
                y.frame();
                let feet = y.phys.npcs.get(&NPC.0).map_or(y.walker.feet, |b| b.ch.feet);
                (top, aside) = (top.max(feet[2]), aside.max(feet[0].abs()));
            }
            let case = format!("from {start}, item at {item}: top {top}, aside {aside}, at {:?}", y.walker.feet);
            assert_eq!(top > 110.0, climbs, "{case}");
            if climbs {
                assert!(aside < 20.0, "{case}");
                // It stands on top: its walk did not end in the air (a body rising along an
                // edge is called grounded for some frames).
                assert!((y.walker.feet[2] - 116.0).abs() < 2.0 && y.walker.follower.is_none(), "{case}");
            }
        }
    }
}

/// #7152: a walk that ends where a jump comes down ends with the feet on the ground, at every
/// physics rate. A fall counts as landed up to about 3.4 units over it, and the actor stood
/// there, 2.4 units up at 60 Hz and 3.6 at 120, when its walk ended on the landing itself.
#[test]
fn a_walk_that_ends_on_a_landing_leaves_the_feet_on_the_ground() {
    let rock: [Box3; 2] = [([0.0, -60.0, 29.0], [70.0, 60.0, 29.0]), ([0.0, -80.0, 58.0], [70.0, 40.0, 58.0])];
    for hz in [60.0f32, 120.0] {
        for start in [120.0, 121.3, 122.6, 123.9, 125.2] {
            let mut y = yard(&rock, None, &[[0.0, start, 0.0], [0.0, -80.0, 0.0]], None);
            y.dt = 1.0 / hz;
            y.phys.world.params.dt = 1.0 / hz;
            y.walker.speed = 300.0;
            y.walker.reach_for = Some([0.0, -80.0, 140.0]);
            // Some hops fall short: up within 8 s, not on the first try.
            for _ in 0..(8.0 * hz) as usize {
                y.frame();
                if y.walker.follower.is_none() {
                    break;
                }
            }
            let case = format!("{hz} Hz, from {start}: at {:?}", y.walker.feet);
            assert!(y.walker.follower.is_none(), "{case}: still on its way");
            assert!((y.walker.feet[2] - 116.0).abs() < 1.0, "{case}");
        }
    }
}

/// #9899: a jump taken on a detour keeps its way until the actor is down, though the detour
/// ends in the air, and a landing higher than any before is getting on.
#[test]
fn a_jump_holds_what_it_was_decided_on_until_it_lands() {
    use super::super::Leap;
    let feet = [0.0, 0.0, 10.0];
    let mut l = Leap::take_off(None, feet, [1.0, 0.0], [0.0, 1.0], 5.0);
    assert_eq!(l.along, Some([1.0, 0.0]));
    assert_eq!(l.step([10.0, 0.0, 50.0], false, 5.4), (true, false));
    assert_eq!(l.step([20.0, 0.0, 60.0], true, 5.6), (false, true), "50 higher");
    // The next jump of the same climb: down again it has not got on, higher it has.
    let mut l = Leap::take_off(Some(&l), [20.0, 0.0, 10.0], [0.0, 1.0], [0.0, 1.0], 6.0);
    assert_eq!(l.along, None);
    assert_eq!(l.step([20.0, 5.0, 60.0], true, 6.5), (false, false), "climbed before");
    // Hanging in the air it is not held for ever.
    let mut l = Leap::take_off(None, feet, [0.0, 1.0], [0.0, 1.0], 7.0);
    assert_eq!(l.step(feet, false, 7.0 + super::super::LEAP_MAX), (false, false));
}

#[test]
fn a_line_passes_a_box_at_its_distance() {
    let b = [[0.0, 0.0], [10.0, 0.0], [10.0, 100.0], [0.0, 100.0]];
    let p = |x: f32, y: f32| [x, y, 0.0];
    assert_eq!(to_box(p(-20.0, 50.0), p(30.0, 50.0), b), 0.0, "through");
    assert_eq!(to_box(p(5.0, 50.0), p(5.0, 50.0), b), 0.0, "in it");
    assert_eq!(to_box(p(40.0, -50.0), p(40.0, 150.0), b), 30.0);
    assert_eq!(to_box(p(5.0, 130.0), p(5.0, 130.0), b), 30.0);
    assert_eq!(corners_off(b, 5.0), [[-5.0, -5.0], [15.0, -5.0], [15.0, 105.0], [-5.0, 105.0]]);
}

/// A code mod's rig has a walking actor limp for ten seconds and pushes its body aside: it
/// gets no further on its way meanwhile, and then goes on from its body.
#[test]
fn a_walk_waits_for_a_limp_actor_and_goes_on_from_its_body() {
    let mut y = yard(&[], None, &[[0.0, 600.0, 0.0], [0.0, -600.0, 0.0]], None);
    y.walk(2.0);
    let fell = y.walker.feet;
    assert!((300.0..500.0).contains(&fell[1]), "on its way: {fell:?}");
    y.held.insert(NPC.0);
    let w = y.walk(10.0);
    assert!(!w.arrived && flat(y.walker.feet, fell) < 5.0, "{w:?}, {:?}", y.walker.feet);
    // Up where its body lies (`codemod_rig::stand_up`).
    y.held.clear();
    let body = [400.0, fell[1], fell[2]];
    assert!(y.phys.place_npc(NPC.0, body));
    y.walker.feet = body;
    y.walker.tri = fnv_nav::graph::NONE;
    let w = y.walk(1.0);
    assert!(w.jump < 5.0 && flat(y.walker.feet, body) < 150.0, "from its body: {w:?}, {:?}", y.walker.feet);
    let w = y.walk(30.0);
    assert!(w.arrived && w.jump < 5.0, "{w:?}");
}
