//! Facing at an XMarkerHeading when a package arrives there.

use super::*;
use fnv_game::use_weapon::Source;
use fnv_nav::follow::{heading_delta, heading_of};

const MARKER_HEADING: f32 = 2.0;

fn heading_fixture() -> Fixture {
    let mut f = fixture();
    f.data.package_defs.get_mut(&FormId(P_SHOOT)).unwrap().location.as_mut().unwrap().kind =
        LocationKind::NearReference(Some(FormId(HEAD_MARK)));
    f
}

fn arrive_at_heading_marker(s: &mut Sim<'_>) {
    let actor = FormId(R_SHOOTER);
    for _ in 0..60 {
        s.run(0.5);
        if s.ai.agents[&actor].face_to == Some(MARKER_HEADING) {
            break;
        }
    }
    assert_eq!(s.ai.agents[&actor].face_to, Some(MARKER_HEADING));
    let use_weapon = s.game.active_weapon_use(actor).unwrap();
    assert_eq!(use_weapon.source, Source::Package(FormId(P_SHOOT)));
    assert!(use_weapon.in_place);
}

#[test]
fn use_weapon_aims_past_the_markers_heading() {
    let f = heading_fixture();
    let mut s = sim(&f, &[R_SHOOTER]);
    arrive_at_heading_marker(&mut s);

    let actor = FormId(R_SHOOTER);
    let feet = s.feet(R_SHOOTER);
    let target = fnv_ai::goal::place_of_ref(&s.game, FormId(R_LONER)).unwrap();
    let aim = heading_of([target.pos[0] - feet[0], target.pos[1] - feet[1]]);
    let arc = heading_delta(aim, MARKER_HEADING);
    let start = aim + arc * 0.5;
    let dt = 0.05;
    let walker = &mut s.ai.agents.get_mut(&actor).unwrap().walker;
    walker.heading = start;
    let turn = walker.spot_turn_rate * dt;
    assert!(turn > 0.0 && turn < arc.abs() * 0.5, "both turns must take full, opposing steps");

    s.ai.update(&mut s.game, &s.nav, dt);
    let heading = s.ai.agents[&actor].walker.heading;
    assert!(heading_delta(heading, aim).abs() < heading_delta(start, aim).abs(), "heading {heading}, start {start}, aim {aim}");
    s.run(3.0);
    let heading = s.ai.agents[&actor].walker.heading;
    assert!(heading_delta(heading, aim).abs() < 0.05, "heading {heading}, aim {aim}");
}

#[test]
fn use_weapon_aligns_with_the_marker_when_aim_has_no_horizontal_bearing() {
    let f = heading_fixture();
    let mut s = sim(&f, &[R_SHOOTER]);
    arrive_at_heading_marker(&mut s);

    let feet = s.feet(R_SHOOTER);
    s.game.world.get(FormId(R_LONER)).unwrap().pos = [feet[0] + 0.5, feet[1], feet[2]];
    let actor = FormId(R_SHOOTER);
    s.ai.agents.get_mut(&actor).unwrap().walker.heading = 0.0;
    s.run(3.0);

    let a = &s.ai.agents[&actor];
    assert_eq!(a.face_to, None);
    assert!(heading_delta(a.walker.heading, MARKER_HEADING).abs() < 0.05);
}

#[test]
fn travel_aligns_with_the_markers_heading() {
    let f = fixture();
    let mut s = sim(&f, &[R_TO_HEADING]);
    s.run(30.0);

    let a = &s.ai.agents[&FormId(R_TO_HEADING)];
    assert_eq!(a.activity, Activity::There);
    assert!(heading_delta(a.walker.heading, MARKER_HEADING).abs() < 0.05);
}
