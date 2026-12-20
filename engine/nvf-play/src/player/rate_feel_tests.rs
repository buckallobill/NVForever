//! #7152: the player's jump and start at 60 and at 120 physics steps a second, through
//! the whole player step (`super::step`, the inertia, the controller), compared over time.
//! A player reported that at 120 Hz jumps and starting to move felt heavier than at 60.

use super::*;
use crate::phys::{cells::PhysCell, LoadedCell, PhysState};
use std::time::Duration;

/// One sample per frame: seconds since the move began, the character's feet after the
/// frame's steps, and where the player is drawn.
#[derive(Debug, Clone, Copy)]
struct Sample {
    t: f32,
    feet: [f32; 3],
    drawn: [f32; 3],
}

/// What the player does: stand, then run forward for `run_up` seconds, then (with `jump`)
/// jump, keeping the forward key as held. `forward`: hold Forward from the start.
#[derive(Debug, Clone, Copy)]
struct Move {
    forward: bool,
    run_up: f32,
    jump: bool,
}

fn app(hz: f32, inertia: bool) -> App {
    let mut phys = PhysState::default();
    phys.world.set_step(1.0 / hz);
    for x in -1..=2 {
        for y in -1..=1 {
            phys.cells.insert(PhysCell::Exterior(x, y), LoadedCell { refs: Vec::new(), surface: None });
            phys.world.add_terrain((x, y), &vec![0.0; fnv_world::land::SIDE.pow(2)]);
        }
    }
    let feet = phys.arrive_player([0.0, 0.0, 0.0]).feet;
    assert!(phys.player.as_ref().unwrap().grounded);
    // Heading 0 looks along +y: Forward runs north.
    let player = Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet, body_eye: None, body_view: None, placed: None };
    let mut app = App::new();
    app.insert_resource(State::new(PlayState::Playing))
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .insert_resource(MoveSpeeds { walk: 77.0, run: 308.0 })
        .insert_resource(player)
        .insert_resource(phys)
        .init_resource::<Time>()
        .init_resource::<MoveIntent>()
        .init_resource::<Status>()
        .init_resource::<crate::furniture::PlayerSeat>()
        .init_resource::<NoClip>()
        .init_resource::<Lunge>()
        .insert_resource(crate::inertia::MovementInertia::switched(inertia))
        .add_message::<crate::rumble::Landed>()
        .add_message::<crate::falls::Fell>()
        .add_message::<jump_event::JumpStarted>()
        .add_systems(Update, step);
    // Settle on the ground.
    for _ in 0..(hz as usize / 2) {
        frame(&mut app, 1.0 / hz);
    }
    app
}

fn frame(app: &mut App, secs: f32) {
    app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f64(f64::from(secs)));
    app.update();
}

/// The move at `hz` physics steps a second, drawn at `fps` frames a second, for `secs`
/// seconds after the jump (or the start).
fn run(hz: f32, fps: f32, inertia: bool, m: Move, secs: f32) -> Vec<Sample> {
    let mut app = app(hz, inertia);
    let start = app.world().resource::<PhysState>().player.as_ref().unwrap().feet;
    let mut out = Vec::new();
    let frames = ((m.run_up + secs) * fps).round() as usize;
    let jump_at = (m.run_up * fps).round() as usize;
    for i in 0..frames {
        {
            let mut intent = app.world_mut().resource_mut::<MoveIntent>();
            intent.forward = if m.forward { 1.0 } else { 0.0 };
            if m.jump && i == jump_at {
                intent.jump = true;
            }
        }
        frame(&mut app, 1.0 / fps);
        if i >= jump_at {
            let c = app.world().resource::<PhysState>().player.as_ref().unwrap().feet;
            let d = app.world().resource::<Player>().feet;
            let rel = |p: [f32; 3]| [p[0] - start[0], p[1] - start[1], p[2] - start[2]];
            out.push(Sample { t: (i + 1 - jump_at) as f32 / fps, feet: rel(c), drawn: rel(d) });
        }
    }
    out
}

/// The sample of `trace` at `t` seconds, linearly between frames.
fn at(trace: &[Sample], t: f32, drawn: bool) -> [f32; 3] {
    let pick = |s: &Sample| if drawn { s.drawn } else { s.feet };
    let i = trace.partition_point(|s| s.t < t);
    if i == 0 {
        return pick(&trace[0]);
    }
    let Some(b) = trace.get(i) else { return pick(trace.last().unwrap()) };
    let a = &trace[i - 1];
    let u = ((t - a.t) / (b.t - a.t).max(1e-6)).clamp(0.0, 1.0);
    let (pa, pb) = (pick(a), pick(b));
    [pa[0] + (pb[0] - pa[0]) * u, pa[1] + (pb[1] - pa[1]) * u, pa[2] + (pb[2] - pa[2]) * u]
}

/// The largest difference between the 60 Hz and the 120 Hz traces at the 60 Hz frames,
/// per axis (horizontal: the forward distance; vertical: the height).
fn worst(slow: &[Sample], fast: &[Sample], drawn: bool) -> (f32, f32, f32) {
    let (mut along, mut up, mut when) = (0.0f32, 0.0f32, 0.0);
    for s in slow {
        let a = at(slow, s.t, drawn);
        let b = at(fast, s.t, drawn);
        let (dy, dz) = ((a[1] - b[1]).abs(), (a[2] - b[2]).abs());
        if dz > up {
            when = s.t;
        }
        along = along.max(dy);
        up = up.max(dz);
    }
    (along, up, when)
}

fn apex(trace: &[Sample]) -> f32 {
    trace.iter().map(|s| s.feet[2]).fold(f32::MIN, f32::max)
}

/// Seconds from the take-off until the feet are back down, the first sample within a
/// unit of the ground after they rose.
fn air_time(trace: &[Sample]) -> f32 {
    let up = trace.iter().position(|s| s.feet[2] > 1.0).expect("rose");
    trace[up..].iter().find(|s| s.feet[2] <= 1.0).map_or(f32::INFINITY, |s| s.t)
}

const STAND_JUMP: Move = Move { forward: false, run_up: 0.0, jump: true };
const RUN_JUMP: Move = Move { forward: true, run_up: 0.5, jump: true };
const START: Move = Move { forward: true, run_up: 0.0, jump: false };

/// A jump and a start at 120 steps a second follow the same heights and distances over
/// time as at 60, with Movement Inertia off and on, drawn at the physics rate (the
/// reporter's frame cap was 120) and at 60 frames a second.
#[test]
fn jumps_and_starts_match_at_60_and_120_hz() {
    let mut rows = Vec::new();
    for inertia in [false, true] {
        for (name, m, secs) in [("stand jump", STAND_JUMP, 1.2), ("run jump", RUN_JUMP, 1.2), ("start", START, 1.0)] {
            let slow = run(60.0, 60.0, inertia, m, secs);
            for (hz, fps) in [(120.0, 120.0), (120.0, 60.0)] {
                let fast = run(hz, fps, inertia, m, secs);
                let feet = worst(&slow, &fast, false);
                let drawn = worst(&slow, &fast, true);
                rows.push(format!(
                    "inertia {inertia} | {name} | {hz} Hz at {fps} fps | feet: along {:.2} up {:.2} (at {:.3} s) | drawn: along {:.2} up {:.2} | apex {:.2}/{:.2} | air {:.3}/{:.3} | travelled {:.1}/{:.1}",
                    feet.0,
                    feet.1,
                    feet.2,
                    drawn.0,
                    drawn.1,
                    apex(&slow),
                    apex(&fast),
                    if m.jump { air_time(&slow) } else { 0.0 },
                    if m.jump { air_time(&fast) } else { 0.0 },
                    slow.last().unwrap().feet[1],
                    fast.last().unwrap().feet[1],
                ));
                let ctx = format!("inertia {inertia}, {name}, {hz} Hz at {fps} fps");
                if m.jump {
                    assert!((apex(&slow) - apex(&fast)).abs() < 0.5, "{ctx}: apex {} vs {}", apex(&slow), apex(&fast));
                    assert!((air_time(&slow) - air_time(&fast)).abs() <= 1.0 / 60.0 + 1e-3, "{ctx}: air time {} vs {}", air_time(&slow), air_time(&fast));
                }
                // Over time the feet go alike: the same heights, and the same distance to
                // within 1.3 units (Movement Inertia's spring; none without it). Drawn, the
                // player is one step behind the last step (`PhysState::draw_alpha`): at 60
                // Hz 1/120 s more than at 120, about 2.6 units at run speed and 2.4 up at
                // the take-off.
                let most = if inertia { 2.0 } else { 0.1 };
                assert!(feet.0 < most && feet.1 < 0.1, "{ctx}: the feet differ by {feet:?}");
                assert!(drawn.0 < 4.0 && drawn.1 < 2.5, "{ctx}: the drawn feet differ by {drawn:?}");
            }
        }
    }
    eprintln!("{}", rows.join("\n"));
}

/// From the take-off to the landing the character is off the ground and never counted as
/// having walked off an edge, at either rate: a jump is not a step down (which lands the
/// moment the ground is within the step height, and whose drawn height is smoothed as
/// the ground's, `crate::phys::step_lift::footing`).
#[test]
fn a_jump_is_in_the_air_from_its_first_step_at_every_rate() {
    for hz in [60.0f32, 120.0, 144.0, 160.0] {
        let mut app = app(hz, false);
        app.world_mut().resource_mut::<MoveIntent>().jump = true;
        let mut log = Vec::new();
        for i in 0..(hz as usize) {
            frame(&mut app, 1.0 / hz);
            let c = app.world().resource::<PhysState>().player.as_ref().unwrap();
            let footing = crate::phys::step_lift::footing(c);
            log.push((i, c.feet[2], c.vertical_speed, c.grounded, c.walked_off_z, footing));
            if c.vertical_speed <= 0.0 && c.grounded {
                break;
            }
        }
        let rising: Vec<_> = log.iter().filter(|s| s.2 > 0.0).collect();
        assert!(!rising.is_empty(), "{hz} Hz: no jump: {log:?}");
        assert!(log.iter().filter(|s| s.2 != 0.0).all(|s| !s.3 && s.4.is_none() && !s.5), "{hz} Hz: on the ground or walked off during the jump: {log:?}");
    }
}
