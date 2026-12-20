use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};

fn pov_app() -> App {
    let mut app = app();
    app.init_resource::<Time<Real>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<ControlLocks>()
        .init_resource::<crate::furniture::PlayerSeat>()
        .insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 112.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        })
        .add_systems(Update, crate::player::mouse_look.after(read_controls));
    app.world_mut().spawn((PrimaryWindow, CursorOptions {
        grab_mode: CursorGrabMode::Confined,
        ..default()
    }));
    app
}

fn pov_button<B: Copy + Eq + std::hash::Hash + Send + Sync + 'static>(app: &mut App, button: B, down: bool) {
    let mut buttons = app.world_mut().resource_mut::<ButtonInput<B>>();
    if down {
        buttons.press(button);
    } else {
        buttons.release(button);
    }
}

fn pov_frame(app: &mut App, millis: u64, dx: f32) {
    let world = app.world_mut();
    world.resource_mut::<Time<Real>>().advance_by(Duration::from_millis(millis));
    world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(dx, 0.0);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
}

#[test]
fn toggle_pov_quick_f_and_middle_mouse_taps_with_motion_switch_both_ways() {
    let buttons: [fn(&mut App, bool); 2] = [
        |app, down| pov_button(app, KeyCode::KeyF, down),
        |app, down| pov_button(app, MouseButton::Middle, down),
    ];
    for button in buttons {
        let mut app = pov_app();
        for (before, after) in [(Pov::First, Pov::Third), (Pov::Third, Pov::First)] {
            let heading = app.world().resource::<Player>().heading;
            button(&mut app, true);
            // This long frame elapsed before the press was seen, so it does not arm orbit.
            pov_frame(&mut app, 300, 10.0);
            pov_frame(&mut app, 248, 10.0);
            let held = control(&app);
            assert_eq!(held.pov, before);
            assert!(held.orbit.held && !held.orbit.moved && !held.orbit.active());
            assert!(app.world().resource::<Player>().heading > heading);
            button(&mut app, false);
            pov_frame(&mut app, 1, 10.0);
            assert_eq!(control(&app).pov, after);
            assert!(!control(&app).orbit.held);
        }
    }
}

#[test]
fn toggle_pov_hold_orbits_at_the_threshold_and_preserves_vanity_release() {
    for (before, return_first, after) in [
        (Pov::Third, false, Pov::Third),
        (Pov::First, true, Pov::First),
        (Pov::First, false, Pov::Third),
    ] {
        let mut app = pov_app();
        app.world_mut().resource_mut::<PlayerControl>().pov = before;
        app.insert_resource(crate::tweaks::TweakSettings { vanity_returns_first: return_first, ..default() });
        pov_button(&mut app, MouseButton::Middle, true);
        pov_frame(&mut app, 0, 0.0);
        pov_frame(&mut app, 249, 5.0);
        assert!(!control(&app).orbit.moved);
        let heading = app.world().resource::<Player>().heading;
        pov_frame(&mut app, 1, 5.0);
        let orbit = control(&app).orbit;
        assert!(orbit.moved && orbit.active() && orbit.yaw > 0.0);
        assert_eq!(app.world().resource::<Player>().heading, heading);
        assert!(control(&app).own_third_person());
        pov_button(&mut app, MouseButton::Middle, false);
        pov_frame(&mut app, 1, 0.0);
        assert_eq!(control(&app).pov, after);
        assert_eq!(control(&app).orbit, orbit.released());
    }
}
