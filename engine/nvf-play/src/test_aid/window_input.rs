//! Timed window messages that ButtonInput alone cannot express.
use super::{take_due, timed, HandsOn};
use crate::bindings::ModTextFocus;
use crate::pause::{aid_key, typed_keys, AidTime};
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseMotion;
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

const ENV: &str = "NVF_PLAY_TEST_INPUT";

#[derive(Clone, Debug)]
enum Step {
    Mouse(Vec2),
    Type(String),
    Submit,
}

#[derive(Resource)]
struct Steps {
    due: Vec<(f32, Step)>,
    mouse: bool,
}

fn parse(value: &str) -> Result<Steps, String> {
    let mut due = Vec::new();
    let mut mouse = false;
    for (at, op) in timed(value)? {
        if !at.is_finite() || at < 0.0 {
            return Err(format!("bad time {at}"));
        }
        let step = if let Some(pair) = op.strip_prefix("mouse:") {
            let bad = || format!("expected mouse:<dx>:<dy>, got {op:?}");
            let (x, y) = pair.split_once(':').ok_or_else(bad)?;
            let number = |s: &str| s.trim().parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(bad);
            mouse = true;
            Step::Mouse(Vec2::new(number(x)?, number(y)?))
        } else if let Some(s) = op.strip_prefix("text:").filter(|s| !s.is_empty() && !s.chars().any(char::is_control)) {
            Step::Type(s.to_owned())
        } else if op == "submit" {
            Step::Submit
        } else {
            return Err(format!("expected mouse:<dx>:<dy>, text:<text> or submit, got {op:?}"));
        };
        due.push((at, step));
    }
    Ok(Steps { due, mouse })
}

pub(super) fn setup(app: &mut App) {
    let Ok(value) = std::env::var(ENV) else { return };
    match parse(&value) {
        Ok(steps) => {
            app.insert_resource(steps).add_systems(PreUpdate, drive.before(bevy::input::InputSystems));
        }
        Err(e) => warn!("{ENV}: {e}"),
    }
}

fn drive(
    time: AidTime,
    mut steps: ResMut<Steps>,
    mut up: Local<Vec<KeyboardInput>>,
    mut keys: MessageWriter<KeyboardInput>,
    mut motion: ResMut<Messages<MouseMotion>>,
    windows: Query<Entity, With<PrimaryWindow>>,
    (focus, hands): (Option<Res<ModTextFocus>>, Res<HandsOn>),
) {
    // Unattended mod cameras sample motion even without a cursor grab. Only a
    // scripted mouse stream owns motion, including its quiet frames.
    if steps.mouse && !hands.0 {
        motion.clear();
    }
    for release in up.drain(..) {
        keys.write(release);
    }
    let Some(now) = time.world_secs() else { return };
    let window = windows.single().unwrap_or(Entity::PLACEHOLDER);
    for step in take_due(&mut steps.due, now) {
        let batch = match step {
            Step::Mouse(delta) => {
                motion.write(MouseMotion { delta });
                info!("{ENV} at {now:.3}: mouse {delta:?}");
                continue;
            }
            _ if !focus.as_ref().is_some_and(|f| f.0) => {
                warn!("{ENV} at {now:.3}: skipped input without mod text focus");
                continue;
            }
            Step::Type(s) => {
                info!("{ENV} at {now:.3}: type {s:?}");
                typed_keys(&s)
            }
            Step::Submit => {
                info!("{ENV} at {now:.3}: submit");
                vec![aid_key(KeyCode::Enter, Key::Enter, Some("\r"))]
            }
        };
        for mut key in batch {
            key.window = window;
            up.push(KeyboardInput { state: ButtonState::Released, text: None, ..key.clone() });
            keys.write(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::mouse::AccumulatedMouseMotion;

    fn app(value: &str) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin))
            .init_resource::<crate::pause::PlayClock>()
            .insert_resource(HandsOn(false))
            .insert_resource(parse(value).unwrap())
            .add_systems(PreUpdate, drive.before(bevy::input::InputSystems));
        super::super::leave_out_desktop_input(&mut app);
        app
    }

    #[test]
    fn mouse_counts_accumulate_once_and_rest_even_with_desktop_motion() {
        let mut app = app("0:mouse:-4:2,0:mouse:1:-0.5,100:mouse:40:0");
        for expected in [Vec2::new(-3.0, 1.5), Vec2::ZERO] {
            app.world_mut().write_message(MouseMotion { delta: Vec2::X });
            app.update();
            assert_eq!(app.world().resource::<AccumulatedMouseMotion>().delta, expected);
        }
        assert_eq!(app.world().resource::<Steps>().due.len(), 1);
    }

    #[test]
    fn typed_text_and_submit_reach_the_window_and_release_once() {
        let mut app = app("0:text:Sage,0:submit");
        let window = app.world_mut().spawn((Window::default(), PrimaryWindow)).id();
        app.insert_resource(ModTextFocus(true));
        app.update();
        let events: Vec<_> = app.world().resource::<Messages<KeyboardInput>>().iter_current_update_messages().collect();
        assert_eq!(events.len(), 5);
        assert!(events.iter().all(|k| k.window == window && k.state == ButtonState::Pressed));
        assert_eq!(events[..4].iter().map(|k| k.text.as_deref().unwrap()).collect::<String>(), "Sage");
        assert_eq!(events[4].key_code, KeyCode::Enter);
        app.insert_resource(ModTextFocus(false));
        app.update();
        let releases: Vec<_> = app.world().resource::<Messages<KeyboardInput>>().iter_current_update_messages().collect();
        assert_eq!(releases.len(), 5);
        assert!(releases.iter().all(|k| k.state == ButtonState::Released && k.text.is_none()));
        app.update();
        assert_eq!(app.world().resource::<Messages<KeyboardInput>>().iter_current_update_messages().count(), 0);
    }

    #[test]
    fn missed_text_never_becomes_gameplay_input_or_retries() {
        let mut app = app("0:text:Sage,0:submit");
        app.update();
        assert_eq!(app.world().resource::<Messages<KeyboardInput>>().iter_current_update_messages().count(), 0);
        app.insert_resource(ModTextFocus(true));
        app.update();
        assert_eq!(app.world().resource::<Messages<KeyboardInput>>().iter_current_update_messages().count(), 0);
    }

    #[test]
    fn rejects_bad_steps_as_a_whole() {
        for bad in ["0:submit,1:mouse:3", "0:mouse:NaN:2", "-1:text:S", "inf:submit", "1:text:", "1:click"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
