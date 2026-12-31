//! Esc in the container and barter menus opens the pause menu over them, and Continue goes
//! back to them as they were (#8995, [`super::OverMenu`]).

use super::*;
use crate::menu::model::{Command, MenuModel, Mode, Quantity, Side};
use crate::menu::{ActiveMenu, FreshMenu, MenuInput, PromptKeys};
use crate::pipboy::{self, KeysTaken};
use fnv_sim::FormId;

/// The container menu on this reference, or the barter menu with this merchant.
fn container() -> Mode {
    Mode::Container(FormId(0x0010_5658))
}

fn barter() -> Mode {
    Mode::Barter(FormId(0x0010_4C79))
}

/// The menu as the player left it: the merchant's (container's) list has the keys, rows
/// chosen and scrolled in both lists.
fn left(mode: Mode) -> MenuModel {
    let mut m = MenuModel::empty(mode, "Refrigerator".into());
    m.focus = Side::Container;
    m.selected = [7, 2];
    m.scroll = [3, 0];
    m
}

fn prompt() -> Quantity {
    Quantity { cmd: Command::One, side: Side::Container, row: 7, item: None, units: None, max: 20, amount: 6, label: None }
}

/// The pause menu's open, keys and resume, the menus' keys and the prompt's, and the menus'
/// and the pause menu's close on leaving `Menu`, as the plugins order them; `model` open in
/// `state` (`Menu`, or `Dialogue` for a barter over a conversation).
fn menu_app(model: MenuModel, state: PlayState) -> App {
    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .insert_state(state)
        .init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Time>().init_resource::<Time<Real>>().init_resource::<PlayClock>()
        .init_resource::<PauseAid>().init_resource::<Paused>().init_resource::<Page>()
        .init_resource::<PauseView>().init_resource::<Settings>()
        .init_resource::<crate::graphics_resume::GraphicsResume>()
        .init_resource::<PageRequest>().init_resource::<LoadList>().init_resource::<PauseStatus>()
        .init_resource::<Listening>().init_resource::<SettingsLayout>().init_resource::<OverMenu>()
        .init_resource::<Assets<Image>>().insert_resource(crate::save::SaveConfig::with_dir(None))
        .add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>()
        .add_message::<MainMenuRequest>().add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>()
        .add_message::<MenuInput>()
        .init_resource::<KeysTaken>().init_resource::<PromptKeys>().init_resource::<FreshMenu>()
        .init_resource::<crate::pad::MenuKeys>()
        .insert_resource(ActiveMenu(Some(model)));
    app.add_systems(First, pipboy::clear_keys_taken)
        .add_systems(
            Update,
            (
                (choose, finish_resume).chain(),
                open.run_if(
                    in_state(PlayState::Playing)
                        .or_else(in_state(PlayState::Dialogue))
                        .and_then(crate::menu::no_menu)
                        .or_else(crate::menu::esc_pauses),
                )
                .after(choose),
                (crate::menu::quantity_keys, crate::menu::menu_keys).chain().run_if(crate::menu::menu_open).after(open),
            ),
        )
        .add_systems(OnExit(PlayState::Menu), (crate::menu::close_menu, close.after(crate::menu::close_menu)));
    app
}

/// One fresh key press for the next update (the test app has no input system).
fn press(app: &mut App, key: KeyCode) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(key);
}

fn idle(app: &mut App) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    app.update();
}

/// The menu's commands of the last updates.
fn commands(app: &mut App) -> Vec<Command> {
    app.world_mut().resource_mut::<Messages<MenuInput>>().drain().map(|m| m.0).collect()
}

fn state(app: &App) -> PlayState {
    *app.world().resource::<State<PlayState>>().get()
}

fn paused(app: &App) -> bool {
    app.world().resource::<Paused>().0
}

fn over(app: &App) -> OverMenu {
    *app.world().resource::<OverMenu>()
}

/// The open menu's kind, list with the keys, selected rows, scroll and prompt.
type Left = (Mode, Side, [usize; 2], [usize; 2], Option<Quantity>);

/// The open menu as [`Left`] has it.
fn as_left(app: &App) -> Option<Left> {
    app.world().resource::<ActiveMenu>().0.as_ref().map(|m| (m.mode, m.focus, m.selected, m.scroll, m.quantity))
}

fn pause_and_come_back(mode: Mode, close: KeyCode, want: OverMenu) {
    let mut app = menu_app(left(mode), PlayState::Menu);
    let before = as_left(&app);
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(paused(&app), "{mode:?}: Esc opens the pause menu");
    assert_eq!(over(&app), want);
    assert_eq!(commands(&mut app), [], "{mode:?}: the menu is not closed");
    // The menu holds `Menu` already: no transition, which would close it.
    assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Menu);
    assert_eq!(as_left(&app), before, "{mode:?} waits under the pause menu");
    // Its keys are not its own under the pause menu: neither its close nor its rows (Down
    // moves the pause menu's choice; Enter would pick it, so it is left out).
    for key in [close, KeyCode::Tab, KeyCode::ArrowDown, KeyCode::KeyR] {
        press(&mut app, key);
        app.update();
        assert_eq!(commands(&mut app), [], "{mode:?}: {key:?} under the pause menu");
        assert!(paused(&app), "{mode:?}: {key:?} under the pause menu");
    }
    // Esc on the main page: Continue, back to the menu as it was.
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(!paused(&app), "{mode:?}: Esc resumes");
    assert_eq!(over(&app), OverMenu::No);
    assert_eq!(commands(&mut app), [], "{mode:?}: the resuming Esc is not the menu's");
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Menu, "{mode:?} still holds the game");
    assert!(!paused(&app), "{mode:?}: the resuming Esc did not open it again");
    assert_eq!(as_left(&app), before, "{mode:?}: list, rows and scroll as left");
    // Its keys are its own again, and its close key closes it.
    press(&mut app, KeyCode::ArrowDown);
    app.update();
    assert_eq!(commands(&mut app), [Command::Down], "{mode:?}: Down");
    press(&mut app, close);
    app.update();
    assert_eq!(commands(&mut app), [Command::Close], "{mode:?}: {close:?} closes it");
    // And Esc pauses over it again.
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(paused(&app), "{mode:?}: Esc again");
}

#[test]
fn esc_in_the_container_menu_pauses_over_it_and_continue_goes_back() {
    pause_and_come_back(container(), KeyCode::KeyE, OverMenu::Container);
}

#[test]
fn esc_in_the_barter_menu_pauses_over_it_and_continue_goes_back() {
    pause_and_come_back(barter(), KeyCode::KeyX, OverMenu::Barter);
}

#[test]
fn esc_in_a_barter_over_a_conversation_pauses_and_continue_goes_back_to_both() {
    pause_over_a_talk(barter(), OverMenu::BarterTalk, KeyCode::KeyX);
}

/// What `key` does in `mode` with Activate on `activate` (E's own when None), on `device`.
fn with_activate_on(mode: Mode, activate: Option<KeyCode>, device: crate::bindings::InputDevice, key: KeyCode) -> Vec<Command> {
    let mut app = menu_app(left(mode), PlayState::Menu);
    let mut b = crate::bindings::Bindings::default();
    if let Some(k) = activate {
        b.rebind(crate::bindings::Control::Activate, crate::bindings::Input::Key(k));
    }
    b.device = device;
    app.insert_resource(b);
    press(&mut app, key);
    app.update();
    commands(&mut app)
}

/// #10963: with Activate moved off E, the key that opened the container closes it, as E
/// does by default; E and Tab still do, and a key the menu uses keeps its use.
#[test]
fn the_players_activate_key_closes_the_container_menu() {
    use crate::bindings::InputDevice::{Controller, KeyboardMouse};
    let on = |activate, key| with_activate_on(container(), activate, KeyboardMouse, key);
    for key in [KeyCode::KeyF, KeyCode::KeyE, KeyCode::Tab] {
        assert_eq!(on(Some(KeyCode::KeyF), key), [Command::Close], "{key:?} with Activate on F");
    }
    assert_eq!(on(None, KeyCode::KeyF), [], "F is nothing to the menu with Activate on E");
    // The menu's own keys first.
    assert_eq!(on(Some(KeyCode::KeyR), KeyCode::KeyR), [Command::TakeAll]);
    assert_eq!(on(Some(KeyCode::KeyS), KeyCode::KeyS), [Command::Down]);
    assert_eq!(on(Some(KeyCode::Space), KeyCode::Space), [Command::One]);
    // A trader's menu is opened by no key: its X stays the only letter that leaves it.
    assert_eq!(with_activate_on(barter(), Some(KeyCode::KeyF), KeyboardMouse, KeyCode::KeyF), []);
    assert_eq!(with_activate_on(barter(), Some(KeyCode::KeyF), KeyboardMouse, KeyCode::KeyX), [Command::Close]);
    // On a controller B closes; the keyboard's binding is not in use.
    assert_eq!(with_activate_on(container(), Some(KeyCode::KeyF), Controller, KeyCode::KeyF), []);
}

/// A companion's inventory over the conversation (#10060): as the barter.
#[test]
fn esc_in_a_container_over_a_conversation_pauses_and_continue_goes_back_to_both() {
    pause_over_a_talk(container(), OverMenu::ContainerTalk, KeyCode::KeyE);
}

fn pause_over_a_talk(mode: Mode, want: OverMenu, close: KeyCode) {
    let mut app = menu_app(left(mode), PlayState::Dialogue);
    let before = as_left(&app);
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(paused(&app));
    assert_eq!(over(&app), want);
    assert_eq!(commands(&mut app), []);
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Menu, "the pause menu holds the game, as over any conversation");
    assert_eq!(as_left(&app), before, "the menu waits under it");
    press(&mut app, KeyCode::Escape);
    app.update();
    assert_eq!(over(&app), OverMenu::BackToTalk);
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Dialogue, "back to the conversation");
    assert!(!paused(&app));
    assert_eq!(over(&app), OverMenu::No);
    assert_eq!(as_left(&app), before, "the menu kept on the way, as left");
    assert_eq!(commands(&mut app), []);
    press(&mut app, close);
    app.update();
    assert_eq!(commands(&mut app), [Command::Close], "its key still closes it");
}

#[test]
fn the_how_many_prompt_waits_under_the_pause_menu() {
    for mode in [container(), barter()] {
        let mut m = left(mode);
        m.quantity = Some(prompt());
        let mut app = menu_app(m, PlayState::Menu);
        let before = as_left(&app);
        press(&mut app, KeyCode::Escape);
        app.update();
        assert!(paused(&app), "{mode:?}: Esc pauses over \"How many?\"");
        assert_eq!(commands(&mut app), [], "{mode:?}: the prompt is not cancelled");
        press(&mut app, KeyCode::ArrowRight);
        app.update();
        assert_eq!(commands(&mut app), [], "{mode:?}: the prompt's keys are the pause menu's");
        press(&mut app, KeyCode::Escape);
        app.update();
        idle(&mut app);
        assert!(!paused(&app));
        assert_eq!(as_left(&app), before, "{mode:?}: the prompt as left, its amount too");
        assert_eq!(commands(&mut app), []);
        press(&mut app, KeyCode::KeyE);
        app.update();
        assert_eq!(commands(&mut app), [Command::AmountCancel], "{mode:?}: E cancels it");
    }
}

#[test]
fn a_controllers_b_still_closes_the_menus_and_cancels_the_prompt() {
    for mode in [container(), barter()] {
        let mut app = menu_app(left(mode), PlayState::Menu);
        app.insert_resource(crate::pad::MenuKeys::with_back(true));
        press(&mut app, KeyCode::Escape);
        app.update();
        assert!(!paused(&app), "{mode:?}: B is not Start");
        assert_eq!(commands(&mut app), [Command::Close], "{mode:?}: B closes the menu");

        let mut m = left(mode);
        m.quantity = Some(prompt());
        let mut app = menu_app(m, PlayState::Menu);
        app.insert_resource(crate::pad::MenuKeys::with_back(true));
        press(&mut app, KeyCode::Escape);
        app.update();
        assert!(!paused(&app), "{mode:?}");
        assert_eq!(commands(&mut app), [Command::AmountCancel], "{mode:?}: B cancels \"How many?\"");
    }
}

#[test]
fn esc_on_the_frame_the_menu_opened_does_not_pause() {
    let mut app = menu_app(left(container()), PlayState::Menu);
    app.insert_resource(FreshMenu(true));
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(!paused(&app));
}

#[test]
fn a_load_from_the_pause_menu_closes_the_menu_under_it() {
    for (mode, at) in [(container(), PlayState::Menu), (barter(), PlayState::Menu), (barter(), PlayState::Dialogue)] {
        let mut app = menu_app(left(mode), at);
        press(&mut app, KeyCode::Escape);
        app.update();
        idle(&mut app);
        assert!(paused(&app), "{mode:?} in {at:?}");
        assert_eq!(state(&app), PlayState::Menu);
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Loading);
        idle(&mut app);
        assert_eq!(state(&app), PlayState::Loading);
        assert!(app.world().resource::<ActiveMenu>().0.is_none(), "{mode:?} in {at:?}: the menu is closed");
        assert!(!paused(&app));
        assert_eq!(over(&app), OverMenu::No);
    }
}

/// Save from the pause menu opened over the container or barter menu: the menu under it
/// holds no save up (a menu open on its own does), and the save keeps no open menu.
#[test]
fn the_menu_under_the_pause_menu_does_not_refuse_a_save_and_is_not_saved_open() {
    for (mode, code, want) in [(container(), crate::script::MENU_CONTAINER, OverMenu::Container), (barter(), crate::script::MENU_BARTER, OverMenu::Barter)] {
        let mut world = World::new();
        let mut script = crate::script::ScriptState::over_no_plugins();
        script.rt.as_mut().unwrap().game.open_menu(code);
        let mut snapshot = script.rt.as_ref().unwrap().game.snapshot();
        world.insert_resource(script);
        world.init_resource::<crate::loading::Loading>();
        world.insert_resource(State::new(PlayState::Menu));
        world.insert_resource(ActiveMenu(Some(left(mode))));
        world.insert_resource(Paused(true));
        world.insert_resource(want);
        assert_eq!(crate::save::not_now(&world), None, "{mode:?}: paused over it");
        world.insert_resource(OverMenu::No);
        assert!(crate::save::not_now(&world).is_some(), "{mode:?}: under a pause menu not opened over it");
        world.insert_resource(Paused(false));
        world.insert_resource(want);
        assert!(crate::save::not_now(&world).is_some(), "{mode:?} alone");

        assert_eq!(snapshot.menu, Some(code));
        crate::save::leave_out_menu_under_pause(&mut snapshot, OverMenu::No);
        assert_eq!(snapshot.menu, Some(code), "{mode:?}: no pause menu over it, the save keeps it");
        crate::save::leave_out_menu_under_pause(&mut snapshot, OverMenu::Full);
        assert_eq!(snapshot.menu, Some(code), "{mode:?}: the pause menu is over another menu");
        crate::save::leave_out_menu_under_pause(&mut snapshot, want);
        assert_eq!(snapshot.menu, None, "{mode:?}: the save is loaded with the menu closed");
    }
}

#[test]
fn the_log_says_where_the_menu_stands() {
    let mut m = left(barter());
    m.quantity = Some(prompt());
    assert_eq!(m.at(), "\"Refrigerator\" merchant list, rows 7|2, first 3|0, How many? 6 of 20");
    let m = left(container());
    assert_eq!(m.at(), "\"Refrigerator\" container list, rows 7|2, first 3|0");
}
