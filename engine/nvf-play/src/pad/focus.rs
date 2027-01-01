//! The controllers when the window loses the focus or a controller goes [design, #10909].
//!
//! The backends report a controller's changes, not its state. Windows Gaming Input, which
//! gilrs reads on Windows, has nothing for a program whose window has no focus [documented:
//! gilrs 0.11 lib.rs, "Windows Gaming Input requires an in focus window"], so a button let
//! go or a stick back at rest while the player is in another program may never be told, and
//! what was held stayed held. So:
//!
//! - when the last window of the game loses the focus, every controller's buttons, triggers
//!   and sticks are let go ([`let_go`]); each counts again from its next change. The holds
//!   waiting for a release (`crate::bindings::cancel_input_holds`) and the binding kinds'
//!   (`super::resolver`) are cancelled first, so letting go is no tap;
//! - a controller that goes with something held cancels the same. One that comes back is
//!   new to Bevy, at rest (bevy_input's `gamepad_connection_system`).
//!
//! Not in a run that test aids drive (`crate::test_aid::Unattended`): its controllers are
//! the aids', and such runs share a desktop where windows take the focus from each other.
//! Not in split screen's second game, whose window never has the focus (its controller is
//! let go by the first game, nvforever `split.rs`), nor where the platform has a cover of
//! its own for held input ([`super::PlatformInputGate`]).
//!
//! Log: `window: lost the focus ...`, `window: has the focus`, `controller: ... connected`,
//! `controller: ... disconnected`.

use super::STICK_DEAD;
use crate::bindings::{Bindings, InputDevice};
use bevy::input::gamepad::GamepadInput;
use bevy::prelude::*;
use bevy::window::WindowFocused;
use std::collections::HashMap;

/// What is held on `g`: its pressed buttons, then its sticks and triggers off their rest.
fn held(g: &Gamepad) -> Vec<String> {
    let mut out: Vec<String> = g.get_pressed().map(|b| format!("{b:?}")).collect();
    out.sort();
    let sticks = [("left stick", g.left_stick()), ("right stick", g.right_stick())];
    out.extend(sticks.into_iter().filter(|(_, v)| v.length() > STICK_DEAD).map(|(n, _)| n.to_string()));
    out
}

/// Everything on `g` let go: its buttons come up this frame, its axes are at rest.
fn let_go(g: &mut Gamepad) {
    g.digital_mut().release_all();
    let inputs: Vec<GamepadInput> = g.get_analog_axes().copied().collect();
    for i in inputs {
        g.analog_mut().set(i, 0.0);
    }
}

/// The actions waiting for a controller's release, cancelled while a controller is the input
/// device (the keyboard's are the keyboard's).
fn cancel_holds(world: &mut World) {
    if world.get_resource::<Bindings>().is_none_or(|b| b.device != InputDevice::Controller) {
        return;
    }
    crate::bindings::cancel_input_holds(world);
    if let Some(mut r) = world.get_resource_mut::<super::resolver::PadResolver>() {
        r.clear();
    }
}

/// Lets go of the controllers as the window loses the focus and cancels a gone controller's
/// holds (module notes): after Bevy read the controllers, before anything acts on them.
#[allow(clippy::type_complexity)]
pub(super) fn follow(
    mut commands: Commands,
    mut focus: MessageReader<WindowFocused>,
    windows: Query<(Entity, &Window)>,
    mut pads: Query<(Entity, &mut Gamepad, Option<&Name>)>,
    mut gone: RemovedComponents<Gamepad>,
    (unattended, player_two, cover): (Option<Res<crate::test_aid::Unattended>>, Option<Res<crate::split_screen::PlayerTwo>>, Option<Res<super::PlatformInputGate>>),
    mut holding: Local<HashMap<Entity, bool>>,
) {
    let mut cancel = false;
    for e in gone.read() {
        cancel |= holding.remove(&e).unwrap_or(false);
    }
    // Away and back within a frame is a loss too: what came up meanwhile was not told.
    let mut lost = false;
    for f in focus.read() {
        if f.focused {
            info!("window: has the focus");
        } else if !windows.iter().any(|(e, w)| e != f.window && w.focused) {
            lost = true;
        }
    }
    if lost {
        let keeps = unattended.is_some_and(|u| u.0) || player_two.is_some() || cover.is_some();
        let mut told = Vec::new();
        if !keeps {
            for (e, mut g, name) in &mut pads {
                let was = held(&g);
                // Below the dead zone too: a trigger a little in is not told back either.
                let_go(&mut g);
                if !was.is_empty() {
                    cancel = true;
                    told.push(format!("{} ({e}): {}", name.map_or("a controller", |n| n.as_str()), was.join(", ")));
                }
            }
        }
        info!("window: lost the focus{}{}", if told.is_empty() { "" } else { ", let go: " }, told.join("; "));
    }
    for (e, g, _) in &pads {
        holding.insert(e, !held(g).is_empty());
    }
    if cancel {
        commands.queue(cancel_holds);
    }
}

/// A controller as the log names it: its name and what it says it is (vendor:product).
fn identity(name: Option<&Name>, g: &Gamepad) -> String {
    let id = |v: Option<u16>| v.map_or_else(|| "?".to_string(), |v| format!("{v:04X}"));
    format!("{} [{}:{}]", name.map_or("a controller", |n| n.as_str()), id(g.vendor_id()), id(g.product_id()))
}

/// A controller's arrival and departure, in the log, with how many are left: the same one
/// back under another entity while the first never went is two for one controller.
pub(super) fn log_pads(
    added: Query<(Entity, Option<&Name>, &Gamepad), Added<Gamepad>>,
    all: Query<(), With<Gamepad>>,
    mut gone: RemovedComponents<Gamepad>,
    mut known: Local<HashMap<Entity, String>>,
) {
    for e in gone.read() {
        let who = known.remove(&e).unwrap_or_else(|| "a controller".into());
        info!("controller: {who} disconnected ({e}), {} connected", all.iter().count());
    }
    for (e, name, g) in &added {
        let who = identity(name, g);
        info!("controller: {who} connected ({e}), {} connected", all.iter().count());
        known.insert(e, who);
    }
}

#[cfg(test)]
mod tests {
    use super::super::device::test_support::{control_button, playing_app};
    use super::*;
    use crate::bindings::Control;
    use crate::control::{PlayerControl, Pov};
    use bevy::input::gamepad::{GamepadConnection, GamepadConnectionEvent, RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent};

    /// A game played on a controller, its window with the focus.
    fn app() -> (App, Entity, Entity) {
        let (mut app, pad) = playing_app(InputDevice::Controller);
        app.add_message::<WindowFocused>().add_systems(PreUpdate, follow.after(bevy::input::InputSystems).before(super::super::device::automatic));
        let window = app.world_mut().spawn(Window { focused: true, ..default() }).id();
        app.update();
        (app, pad, window)
    }

    /// The window's focus changes, as winit tells it.
    fn focus(app: &mut App, window: Entity, focused: bool) {
        app.world_mut().get_mut::<Window>(window).unwrap().focused = focused;
        app.world_mut().write_message(WindowFocused { window, focused });
    }

    fn button(app: &mut App, pad: Entity, b: GamepadButton, value: f32) {
        app.world_mut().write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, b, value)));
    }

    fn stick(app: &mut App, pad: Entity, value: f32) {
        app.world_mut().write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, GamepadAxis::LeftStickY, value)));
    }

    fn pad_of(app: &App, pad: Entity) -> &Gamepad {
        app.world().get::<Gamepad>(pad).unwrap()
    }

    /// What was held as the player tabbed out is let go, though the controller tells
    /// nothing more, and works as before from its next change.
    #[test]
    fn what_was_held_is_let_go_with_the_focus_and_works_again_after() {
        let (mut app, pad, window) = app();
        button(&mut app, pad, GamepadButton::East, 1.0);
        button(&mut app, pad, GamepadButton::RightTrigger2, 1.0);
        stick(&mut app, pad, 1.0);
        app.update();
        assert_eq!(held(pad_of(&app, pad)), ["East", "RightTrigger2", "left stick"]);

        focus(&mut app, window, false);
        app.update();
        let g = pad_of(&app, pad);
        assert!(held(g).is_empty());
        assert!(g.just_released(GamepadButton::East), "its readers see it come up");
        assert_eq!((g.left_stick(), g.get(GamepadButton::RightTrigger2)), (Vec2::ZERO, Some(0.0)));
        for _ in 0..3 {
            app.update();
        }
        focus(&mut app, window, true);
        app.update();
        assert!(held(pad_of(&app, pad)).is_empty(), "the focus back brings nothing back");

        // The late releases are nothing; the next presses and pushes count.
        button(&mut app, pad, GamepadButton::East, 0.0);
        stick(&mut app, pad, 0.0);
        app.update();
        assert!(held(pad_of(&app, pad)).is_empty());
        button(&mut app, pad, GamepadButton::East, 1.0);
        stick(&mut app, pad, -1.0);
        app.update();
        assert!(pad_of(&app, pad).just_pressed(GamepadButton::East));
        assert_eq!(pad_of(&app, pad).left_stick(), Vec2::NEG_Y);
    }

    /// Tabbed out and back within one frame: the loss still lets go. With nothing held
    /// nothing changes.
    #[test]
    fn a_loss_and_a_return_in_one_frame_lets_go_and_nothing_held_stays_nothing() {
        let (mut app, pad, window) = app();
        stick(&mut app, pad, 1.0);
        app.update();
        focus(&mut app, window, false);
        focus(&mut app, window, true);
        app.update();
        assert!(held(pad_of(&app, pad)).is_empty());
        focus(&mut app, window, false);
        app.update();
        focus(&mut app, window, true);
        app.update();
        button(&mut app, pad, GamepadButton::South, 1.0);
        app.update();
        assert!(pad_of(&app, pad).pressed(GamepadButton::South));
    }

    /// Toggle View held as the player tabs out, or as the controller goes, is no tap: the
    /// view stays, and a tap after it still switches it.
    #[test]
    fn a_hold_cut_short_is_no_tap() {
        for unplugged in [false, true] {
            let (mut app, pad, window) = app();
            let pov = app.world().resource::<PlayerControl>().pov;
            control_button(&mut app, pad, InputDevice::Controller, Control::TogglePov, true);
            app.update();
            assert!(app.world().resource::<PlayerControl>().orbit.held);
            let connection = |c| RawGamepadEvent::Connection(GamepadConnectionEvent::new(pad, c));
            if unplugged {
                let RawGamepadEvent::Connection(c) = connection(GamepadConnection::Disconnected) else { unreachable!() };
                app.world_mut().write_message(c);
            } else {
                focus(&mut app, window, false);
            }
            for _ in 0..3 {
                app.update();
            }
            let c = app.world().resource::<PlayerControl>();
            assert_eq!((c.pov, c.orbit.held), (pov, false), "unplugged: {unplugged}");

            if unplugged {
                let back = GamepadConnection::Connected { name: "Test Pad".into(), vendor_id: Some(1), product_id: Some(2) };
                app.world_mut().write_message(GamepadConnectionEvent::new(pad, back));
                app.update();
                assert!(held(pad_of(&app, pad)).is_empty(), "it comes back at rest");
            } else {
                focus(&mut app, window, true);
                control_button(&mut app, pad, InputDevice::Controller, Control::TogglePov, false);
                app.update();
            }
            for down in [true, false] {
                control_button(&mut app, pad, InputDevice::Controller, Control::TogglePov, down);
                app.update();
            }
            assert_ne!(app.world().resource::<PlayerControl>().pov, pov, "unplugged: {unplugged}: a tap works");
            assert_eq!(if pov == Pov::First { Pov::Third } else { Pov::First }, app.world().resource::<PlayerControl>().pov);
        }
    }

    /// A controller that came back under a new identity while the first never went: the
    /// first, stuck with its stick pushed, does not push for ever, and the new one plays.
    #[test]
    fn a_controller_back_as_a_second_one_leaves_no_stick_pushed() {
        let (mut app, first, window) = app();
        stick(&mut app, first, 1.0);
        app.update();
        focus(&mut app, window, false);
        app.update();
        let second = app.world_mut().spawn(Gamepad::default()).id();
        focus(&mut app, window, true);
        app.update();
        assert!([first, second].iter().all(|p| held(pad_of(&app, *p)).is_empty()));
        stick(&mut app, second, -1.0);
        app.update();
        let sum: Vec2 = [first, second].iter().map(|p| pad_of(&app, *p).left_stick()).sum();
        assert_eq!(sum, Vec2::NEG_Y, "only the new one's push");
    }

    /// Where the focus says nothing about the controllers they are left as they are: a run
    /// the test aids drive, split screen's second game, a platform with its own cover, and
    /// another window of the game taking the focus.
    #[test]
    fn some_games_keep_their_controllers_without_the_focus() {
        type Set = fn(&mut World);
        let cases: [(&str, Set); 4] = [
            ("aids", |w| w.insert_resource(crate::test_aid::Unattended(true))),
            ("player two", |w| w.insert_resource(crate::split_screen::PlayerTwo)),
            ("cover", |w| w.insert_resource(super::super::PlatformInputGate::default())),
            ("another window", |w| {
                w.spawn(Window { focused: true, ..default() });
            }),
        ];
        for (what, set) in cases {
            let (mut app, pad, window) = app();
            set(app.world_mut());
            stick(&mut app, pad, 1.0);
            app.update();
            focus(&mut app, window, false);
            app.update();
            assert_eq!(pad_of(&app, pad).left_stick(), Vec2::Y, "{what}");
        }
    }

    #[test]
    fn the_log_names_a_controller_and_what_it_says_it_is() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin));
        let pad = app.world_mut().spawn_empty().id();
        let known = GamepadConnection::Connected { name: "Test Pad".into(), vendor_id: Some(0x45e), product_id: Some(0xb13) };
        app.world_mut().write_message(GamepadConnectionEvent::new(pad, known));
        app.update();
        let e = app.world().entity(pad);
        assert_eq!(identity(e.get::<Name>(), e.get::<Gamepad>().unwrap()), "Test Pad [045E:0B13]");
        assert_eq!(identity(None, &Gamepad::default()), "a controller [?:?]");
    }
}
