//! The way to a bed a Sleep package names as its place with radius 0 (#9162;
//! docs/spec-notes/furniture.md §7): to the entry marker, round the frame. Synthetic data:
//! a wide bed, its markers, and a navmesh with the bed's frame cut out of it.

use super::*;
use fnv_game::package::{Location, PackageType};

const ACTOR: FormId = FormId(R_SLEEP_C);
const BED_REF: FormId = FormId(BED_C);
/// The bed's origin (`BED_C` of the fixture), nearest to the frame's far end (+Y).
const ORIGIN: [f32; 3] = [10300.0, 10700.0, 0.0];
/// The frame, which the navmesh leaves out: x from, x to, y from, y to.
const FRAME: [f32; 4] = [10200.0, 10400.0, 10600.0, 10750.0];
const LEFT: [f32; 3] = [10185.0, 10700.0, 0.0];
const RIGHT: [f32; 3] = [10415.0, 10700.0, 0.0];
/// Beyond the frame's far end, towards the left side.
const START: [f32; 3] = [10050.0, 10950.0, 0.0];

/// The entry points of the bed; each one a sleeping place of its own.
struct Entries(Vec<[f32; 3]>);

impl FurnitureFacts for Entries {
    fn marker_ids(&self, _: FormId) -> Option<&[u8]> {
        Some(&[1])
    }
    fn fit(&self, _: ActorKind, _: &str, _: FormId) -> Fit {
        Fit::Supported
    }
    fn users_at_once(&self, _: FormId) -> usize {
        self.0.len()
    }
    fn free_entries(&self, _: FormId, _: [f32; 3], _: f32, _: f32, others: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let mut free = self.0.clone();
        for o in others.iter().filter(|_| !self.0.is_empty()) {
            if let Some(i) = (0..free.len()).min_by(|a, b| dist(free[*a], *o).total_cmp(&dist(free[*b], *o))) {
                free.remove(i);
            }
        }
        free
    }
}

/// Cell C's floor in squares of 50, without the triangles whose middle is in one of `out`.
fn floor(out: &[[f32; 4]]) -> NavGraph {
    let mut m = grid_of(3, [10000.0, 10000.0], 20, 50.0, 0.0);
    let kept = |t: &Triangle| {
        let mid = |k: usize| t.v.iter().map(|v| m.vertices[*v as usize][k]).sum::<f32>() / 3.0;
        let (x, y) = (mid(0), mid(1));
        !out.iter().any(|r| x > r[0] && x < r[1] && y > r[2] && y < r[3])
    };
    let mut new = vec![-1i16; m.triangles.len()];
    let mut n = 0;
    for (i, t) in m.triangles.iter().enumerate() {
        if kept(t) {
            new[i] = n;
            n += 1;
        }
    }
    m.triangles = m.triangles.iter().enumerate().filter(|(i, _)| new[*i] >= 0).map(|(_, t)| {
        let mut t = *t;
        t.edges = t.edges.map(|e| if e < 0 { -1 } else { new[e as usize] });
        t
    }).collect();
    NavGraph::assemble(&[(&m, Some(CELL_C), Some(Space::Interior(CELL_C)))])
}

/// The sleeper at `START`, its package of type `ty` near `at`, `radius`.
fn sent(ty: PackageType, at: u32, radius: i32) -> Fixture {
    let mut f = fixture();
    f.refs.refs.get_mut(&ACTOR).unwrap().pos = START;
    let def = f.data.package_defs.get_mut(&FormId(P_SLEEP_C)).unwrap();
    def.ty = ty;
    def.location = Some(Location { kind: LocationKind::NearReference(Some(FormId(at))), radius });
    f
}

fn with<'a>(f: &'a Fixture, actors: &[u32], out: &[[f32; 4]], entries: &[[f32; 3]]) -> Sim<'a> {
    let mut s = sim(f, actors);
    s.nav = floor(out);
    s.ai.set_furniture_facts(Arc::new(Entries(entries.to_vec())));
    s
}

fn trips(s: &Sim, actor: u32) -> Vec<[f32; 3]> {
    s.events(actor).iter().filter_map(|e| if let AiEvent::Trip { to, .. } = e { Some(*to) } else { None }).collect()
}

/// Runs until `actor` uses the bed; every place it was at.
fn to_bed(s: &mut Sim, actor: u32) -> Vec<[f32; 3]> {
    let mut way = vec![s.feet(actor)];
    for _ in 0..240 {
        s.run(0.5);
        way.push(s.feet(actor));
        if s.ai.agents[&FormId(actor)].using == Some(BED_REF) {
            return way;
        }
    }
    panic!("not in bed: {:?}", s.events(actor));
}

/// Whether the straight lines between `way`'s places go through the frame.
fn through_frame(way: &[[f32; 3]]) -> bool {
    let inside = |x: f32, y: f32| x > FRAME[0] + 1.0 && x < FRAME[1] - 1.0 && y > FRAME[2] + 1.0 && y < FRAME[3] - 1.0;
    way.windows(2).any(|w| (0..=50).any(|k| {
        let k = k as f32 / 50.0;
        inside(w[0][0] + (w[1][0] - w[0][0]) * k, w[0][1] + (w[1][1] - w[0][1]) * k)
    }))
}

/// The way there with the engine's last steps, a straight line to the entry point nearest
/// to where the walk ended.
fn whole_way(s: &mut Sim, actor: u32, entries: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let mut way = to_bed(s, actor);
    let end = *way.last().unwrap();
    way.push(*entries.iter().min_by(|a, b| dist(**a, end).total_cmp(&dist(**b, end))).unwrap());
    way
}

#[test]
fn a_sleeper_walks_round_the_frame_to_the_nearer_entry_marker() {
    let f = sent(PackageType::Sleep, BED_C, 0);
    let mut s = with(&f, &[R_SLEEP_C], &[FRAME], &[LEFT, RIGHT]);
    let way = whole_way(&mut s, R_SLEEP_C, &[LEFT, RIGHT]);
    assert!(!through_frame(&way), "{way:?}");
    assert!(dist(s.feet(R_SLEEP_C), LEFT) <= 32.0, "{:?}", s.feet(R_SLEEP_C));
    assert_eq!(trips(&s, R_SLEEP_C), [LEFT]);
}

/// The marker is on the side away from the actor: all the way round.
#[test]
fn a_sleeper_walks_round_to_the_only_marker_on_the_far_side() {
    let f = sent(PackageType::Sleep, BED_C, 0);
    let mut s = with(&f, &[R_SLEEP_C], &[FRAME], &[RIGHT]);
    let way = whole_way(&mut s, R_SLEEP_C, &[RIGHT]);
    assert!(!through_frame(&way), "{way:?}");
    assert!(dist(s.feet(R_SLEEP_C), RIGHT) <= 32.0, "{:?}", s.feet(R_SLEEP_C));
}

/// The left side is against a wall. The navmesh still comes within reach of its marker at
/// the bed's far end, nearer to the actor, but no way leads to it.
#[test]
fn a_bed_against_a_wall_is_entered_from_its_open_side() {
    let f = sent(PackageType::Sleep, BED_C, 0);
    let wall = [10000.0, 10200.0, 10000.0, 10750.0];
    let mut s = with(&f, &[R_SLEEP_C], &[FRAME, wall], &[LEFT, RIGHT]);
    let way = whole_way(&mut s, R_SLEEP_C, &[LEFT, RIGHT]);
    assert!(!through_frame(&way), "{way:?}");
    assert!(dist(s.feet(R_SLEEP_C), RIGHT) <= 32.0, "{:?}", s.feet(R_SLEEP_C));
}

/// No marker within reach of the navmesh: it goes to the bed as near as it can, as
/// before, and still gets in.
#[test]
fn a_bed_whose_markers_are_all_out_of_reach_is_gone_to_as_before() {
    let f = sent(PackageType::Sleep, BED_C, 0);
    let around = [10100.0, 10500.0, 10500.0, 10900.0];
    let mut ends = Vec::new();
    for entries in [&[LEFT, RIGHT][..], &[]] {
        let mut s = with(&f, &[R_SLEEP_C], &[around], entries);
        // Without markers the bed takes one, as furniture nothing is known of.
        if entries.is_empty() {
            s.ai.set_furniture_facts(facts(|_, _, _| Fit::Supported));
        }
        to_bed(&mut s, R_SLEEP_C);
        assert_eq!(trips(&s, R_SLEEP_C), [ORIGIN]);
        ends.push(s.feet(R_SLEEP_C));
    }
    assert_eq!(ends[0], ends[1]);
}

/// Only the bed a Sleep package names with no radius: seats, other packages and a Sleep
/// package with a radius go to the place itself, as before.
#[test]
fn other_packages_and_other_furniture_go_to_the_place_itself() {
    let chair = [10700.0, 10500.0, 0.0];
    let by_chair = [[10640.0, 10500.0, 0.0], [10760.0, 10500.0, 0.0]];
    for (ty, at, radius, to, entries) in [
        (PackageType::Eat, CHAIR_C, 0, chair, by_chair),
        (PackageType::Travel, CHAIR_C, 0, chair, by_chair),
        (PackageType::Sleep, CHAIR_C, 0, chair, by_chair),
        (PackageType::Travel, BED_C, 0, ORIGIN, [LEFT, RIGHT]),
        (PackageType::Sleep, BED_C, 128, ORIGIN, [LEFT, RIGHT]),
    ] {
        let f = sent(ty, at, radius);
        let mut s = with(&f, &[R_SLEEP_C], &[FRAME], &entries);
        s.run(40.0);
        assert_eq!(trips(&s, R_SLEEP_C), [to], "{ty:?} {at:X} {radius}");
        assert_eq!(s.ai.agents[&ACTOR].using, Some(FormId(at)), "{ty:?} {at:X} {radius}");
    }
}

/// Two on their way to one bed with two sleeping places go to a side each, whoever sets
/// off first (#9016): the second does not walk to the first's side and then across.
#[test]
fn two_sleepers_of_one_bed_walk_to_a_side_each() {
    let mut f = sent(PackageType::Sleep, BED_C, 0);
    let second = FormId(R_TO_CHAIR);
    f.refs.refs.get_mut(&second).unwrap().pos = [10060.0, 10850.0, 0.0];
    let sleep = f.data.package_defs[&FormId(P_SLEEP_C)].clone();
    *f.data.package_defs.get_mut(&FormId(P_TO_CHAIR)).unwrap() = sleep;
    let mut s = with(&f, &[R_SLEEP_C, R_TO_CHAIR], &[FRAME], &[LEFT, RIGHT]);
    s.run(40.0);
    let mut to = [trips(&s, R_SLEEP_C), trips(&s, R_TO_CHAIR)].concat();
    to.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(to, [LEFT, RIGHT]);
    for a in [ACTOR, second] {
        assert_eq!(s.ai.agents[&a].using, Some(BED_REF), "{a}");
    }
}

/// The one place of a bed is taken: the second still does not walk into the bed, but to
/// its marker, and does not get in.
#[test]
fn a_sleeper_of_a_full_bed_stops_at_its_marker() {
    let f = sent(PackageType::Sleep, BED_C, 0);
    let mut s = with(&f, &[R_SLEEP_C], &[FRAME], &[RIGHT]);
    player_on(&mut s, Some(BED_C));
    s.run(40.0);
    assert_eq!(trips(&s, R_SLEEP_C), [RIGHT]);
    assert_eq!(s.ai.agents[&ACTOR].using, None);
}

/// Lying in it already (a loaded save puts it at its sleeping place), it stays: no walk
/// out to the marker.
#[test]
fn one_lying_in_its_bed_already_does_not_walk_out_to_the_marker() {
    let mut f = sent(PackageType::Sleep, BED_C, 0);
    f.refs.refs.get_mut(&ACTOR).unwrap().pos = [10290.0, 10710.0, 0.0];
    let mut s = with(&f, &[R_SLEEP_C], &[FRAME], &[LEFT, RIGHT]);
    s.run(5.0);
    assert!(trips(&s, R_SLEEP_C).is_empty());
    assert_eq!(s.ai.agents[&ACTOR].using, Some(BED_REF));
}

/// #10115: a Sleep package "in cell", the sleeper there already and the bed far off: it
/// walks round the frame to the marker first, and gets in once.
#[test]
fn a_sleeper_in_its_cell_walks_to_a_far_beds_marker() {
    let mut f = sent(PackageType::Sleep, BED_C, 0);
    f.data.package_defs.get_mut(&FormId(P_SLEEP_C)).unwrap().location = Some(Location { kind: LocationKind::InCell(Some(FormId(CELL_C))), radius: 0 });
    let mut s = with(&f, &[R_SLEEP_C], &[FRAME], &[RIGHT]);
    let way = whole_way(&mut s, R_SLEEP_C, &[RIGHT]);
    assert!(!through_frame(&way), "{way:?}");
    assert!(dist(s.feet(R_SLEEP_C), RIGHT) <= 32.0, "{:?}", s.feet(R_SLEEP_C));
    assert_eq!(trips(&s, R_SLEEP_C), [RIGHT]);
}
