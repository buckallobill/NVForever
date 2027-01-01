use crate::codemods::m3b_tests::load_hooks;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use fnv_script::vm::XVal;
use nvf_play::{
    bindings::{Binding, Bindings, Control, InputDevice, KeyboardCapture},
    codemod_hooks::ControlConsumeState,
    pad::{binding::PadBinding, device::test_support::keyboard, PadInput},
    script::ScriptState,
    script_input::codemod_input_app,
    PlayState,
};

#[test]
fn code_mods_read_hardware_during_script_holds() {
    use bevy::input::mouse::MouseButtonInput;
    use bevy::input::ButtonState;

    let mut app = codemod_input_app(true);
    let mut consumed = ControlConsumeState::default();
    assert!(consumed.consume("reader", Control::Run));
    app.insert_resource(consumed);
    let key = KeyCode::KeyK;
    let button = MouseButton::Middle;
    {
        let mut bindings = app.world_mut().resource_mut::<Bindings>();
        bindings.device = InputDevice::KeyboardMouse;
        bindings.set(
            Control::Run,
            Binding {
                key: Some(key),
                mouse: Some(button),
            },
        );
    }
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        load_hooks(&mut script);
        let input = &mut script.rt.as_mut().unwrap().game.input;
        input.script_held.insert(0x25); // DIK_K
        input.script_held.insert(fnv_game::script_input::MOUSE_BASE + 2);
    }
    let held = |app: &mut App| {
        app.update();
        let state = app.world().resource::<ScriptState>();
        state.rt.as_ref().unwrap().game.input.control_played(9)
    };
    assert!(!held(&mut app));
    assert!(!held(&mut app));
    keyboard(&mut app, key, true, false);
    assert!(held(&mut app));
    keyboard(&mut app, key, false, false);
    assert!(!held(&mut app));
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(MouseButtonInput {
            button,
            state,
            window: Entity::PLACEHOLDER,
        });
        assert_eq!(held(&mut app), state.is_pressed());
    }
    keyboard(&mut app, key, true, false);
    assert!(held(&mut app));
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let input = &mut script.rt.as_mut().unwrap().game.input;
        input.script_held.clear();
        input.disabled_keys.insert(0x21); // DIK_F
    }
    assert!(held(&mut app), "ReleaseKey cannot release the hardware key");
}

#[test]
fn first_live_enable_in_pause_cannot_see_a_key_or_the_last_prompt() {
    let mut app = codemod_input_app(false);
    app.insert_resource(State::new(PlayState::Menu));
    app.world_mut().resource_mut::<Bindings>().device = InputDevice::KeyboardMouse;
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.senses.activation_prompt_shown = Some(true);
        game.senses.any_prompt_shown = Some(true);
        assert!(!game.in_menu());
    }
    app.update();
    let mut script = app.world_mut().resource_mut::<ScriptState>();
    load_hooks(&mut script);
    let game = &mut script.rt.as_mut().unwrap().game;
    assert!(!game.in_menu());
    assert_ne!(game.input.event_controls.unwrap() & (1 << 5), 0);
    assert_eq!(game.senses.activation_prompt_shown, Some(true));
    let ctx = fnv_game::functions::Ctx {
        unit: "mod".into(),
        opcode: 0,
        on: None,
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    };
    assert_eq!(
        game.invoke_gameplay_extender("IsControlPressed", &ctx, &[XVal::Num(5.0)]),
        Some(Ok(XVal::Num(0.0)))
    );
    assert_eq!(
        game.invoke_gameplay_extender("GetIsActivationPromptShown", &ctx, &[]),
        Some(Ok(XVal::Num(0.0)))
    );
}

#[test]
fn code_mods_read_a_held_control_only_during_focused_play() {
    let mut app = codemod_input_app(false);
    app.insert_resource(State::new(PlayState::Playing))
        .init_resource::<KeyboardCapture>();
    let window = app
        .world_mut()
        .spawn((
            Window {
                focused: true,
                ..default()
            },
            PrimaryWindow,
        ))
        .id();
    let held = |app: &mut App| {
        app.update();
        let state = app.world().resource::<ScriptState>();
        state.rt.as_ref().unwrap().game.input.control_played(9)
    };
    app.update();
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let input = &script.rt.as_ref().unwrap().game.input;
        assert!(input.played_controls.is_none());
        load_hooks(&mut script);
    }
    {
        let mut b = app.world_mut().resource_mut::<Bindings>();
        b.device = InputDevice::KeyboardMouse;
        b.automatic_input_switching = false;
        b.set(
            Control::Run,
            Binding {
                key: Some(KeyCode::KeyK),
                mouse: Some(MouseButton::Middle),
            },
        );
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyK);
    assert!(held(&mut app));
    app.insert_resource(State::new(PlayState::Menu));
    assert!(!held(&mut app));
    app.insert_resource(State::new(PlayState::Playing));
    assert!(held(&mut app));
    app.world_mut().resource_mut::<KeyboardCapture>().0 = true;
    assert!(!held(&mut app));
    app.world_mut().resource_mut::<KeyboardCapture>().0 = false;
    app.world_mut().get_mut::<Window>(window).unwrap().focused = false;
    assert!(!held(&mut app));
    app.world_mut().get_mut::<Window>(window).unwrap().focused = true;
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release_all();
    assert!(!held(&mut app));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Middle);
    assert!(held(&mut app));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release_all();
    {
        let mut b = app.world_mut().resource_mut::<Bindings>();
        b.device = InputDevice::Controller;
        b.set_pad_binding(
            Control::Run,
            Some(PadBinding::Press(PadInput::Button(GamepadButton::West))),
        );
    }
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    assert!(!held(&mut app));
    app.world_mut()
        .get_mut::<Gamepad>(pad)
        .unwrap()
        .digital_mut()
        .press(GamepadButton::West);
    assert!(held(&mut app));
    let disable = |app: &mut App, closed| {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let input = &mut script.rt.as_mut().unwrap().game.input;
        if closed {
            input.disabled_controls.insert(9);
        } else {
            input.disabled_controls.remove(&9);
        }
    };
    disable(&mut app, true);
    assert!(!held(&mut app));
    disable(&mut app, false);
    assert!(!held(&mut app), "a disabled press stays closed until release");
    app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().release(GamepadButton::West);
    assert!(!held(&mut app));
    app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().clear();
    assert!(!held(&mut app));
    app.world_mut().get_mut::<Gamepad>(pad).unwrap().digital_mut().press(GamepadButton::West);
    assert!(held(&mut app));
}
