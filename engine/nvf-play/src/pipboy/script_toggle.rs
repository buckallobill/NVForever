//! The Pip-Boy raised and lowered for the scripts (issue #5713).
//!
//! JohnnyGuitar's TogglePipBoy opens the Pip-Boy's menu code at once, so `MenuMode` and
//! `GetPipBoyMode` read it in the same frame (`fnv_extender::nvse_jg7`), and asks the engine
//! for the real Pip-Boy (`Game::pipboy_requests`). [`scripts_toggle`] raises it on the
//! page asked for, as Tab does (`crate::menu::OpenInventory`), or lowers it.
//!
//! A Pip-Boy code the scripts hold with no Pip-Boy on screen (the request refused: a
//! conversation, the player's controls disabled, the No Pip-Boy in Combat tweak; or a
//! code set some other way) is closed after [`UNSHOWN_SECS`] by [`drop_unshown`]. Before,
//! such a code stayed open: a mod's TogglePipBoy left 1002 open with nothing drawn and every
//! conversation after it waited behind it, its first line held and no dialogue menu shown
//! [observed: player report R-9ZZLN647's log].
//!
//! A script's tap of Tab (TapControl 14, TapKey 15) asked for with the Pip-Boy down means to
//! open it. The tap is pressed the frame after ([`ScriptTab`]); when the player's own Tab has
//! begun to raise the Pip-Boy by then, that press does not close it again (issue #10998).
//!
//! Log: `pipboy: a script (<script> of <plugin>) raises the Pip-Boy on menu <code>` /
//! `… lowers the Pip-Boy`, and `pipboy: menu <code> is open for the scripts with no
//! Pip-Boy on screen for <s> s: closed`.

use super::{Page, Phase, PipBoy};
use crate::menu::model::Command;
use crate::menu::{MenuInput, OpenInventory};
use bevy::prelude::*;
use fnv_game::game::menus;

/// Seconds a Pip-Boy menu code may be open for the scripts with the Pip-Boy down [design:
/// a raise begins within a frame of its request; half a second leaves room for a slow frame].
pub const UNSHOWN_SECS: f32 = 0.5;

/// The page a Pip-Boy menu code opens on.
pub fn page_of(code: u16) -> Page {
    match code {
        menus::STATS => Page::Stats,
        menus::MAP => Page::Data,
        _ => Page::Items,
    }
}

/// The scan code of Tab, as TapKey takes it and TapControl resolves its control to.
const TAB_CODE: u16 = 15;

/// A script's tap of Tab asked for while the Pip-Boy was down (#10998).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptTab {
    /// Asked for this frame; the engine presses it in the next (`crate::script_input`).
    asked: bool,
    /// This frame's Tab press is that tap.
    now: bool,
}

impl ScriptTab {
    /// Whether this frame's Tab was tapped by a script to open the Pip-Boy, so it does not
    /// close one that came up in between.
    pub fn opens(&self) -> bool {
        self.now
    }
}

/// First runs: last frame's asked tap is pressed in this one.
pub(crate) fn turn_script_tab(mut tab: ResMut<ScriptTab>) {
    if *tab != ScriptTab::default() {
        *tab = ScriptTab { asked: false, now: tab.asked };
    }
}

/// Notes a script's tap of Tab with the Pip-Boy down. A mod that opens the Pip-Boy itself on
/// the release of the player's Tab asks for the tap in the very frame in which our own key
/// opens it; its press a frame later closed the Pip-Boy at once [observed: the log of player
/// report #10998, closed within a tenth of a second of opening; hypothesis, the mod not being
/// at hand: that its tap is what closed it].
pub(crate) fn note_script_tab(script: Option<Res<crate::script::ScriptState>>, pip: Res<PipBoy>, mut tab: ResMut<ScriptTab>) {
    let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else { return };
    if pip.phase == Phase::Down && !pip.live && rt.game.input.taps.contains(&TAB_CODE) {
        tab.asked = true;
    }
}

/// The scripts' raises and lowers of the Pip-Boy.
pub fn scripts_toggle(
    script: Option<ResMut<crate::script::ScriptState>>,
    mut pip: ResMut<PipBoy>,
    mut open: MessageWriter<OpenInventory>,
    mut close: MessageWriter<MenuInput>,
) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    if rt.game.pipboy_requests.is_empty() {
        return;
    }
    for r in std::mem::take(&mut rt.game.pipboy_requests) {
        let who = format!("{} of {}", r.script.map_or("no script".to_string(), |s| s.to_string()), if r.plugin.is_empty() { "?" } else { &r.plugin });
        match r.open {
            Some(code) => {
                info!("pipboy: a script ({who}) raises the Pip-Boy on menu {code}");
                if pip.phase == Phase::Down && !pip.live {
                    let page = page_of(code);
                    pip.open_at = Some((page, pip.tabs[page.index()]));
                    open.write(OpenInventory);
                }
            }
            None => {
                info!("pipboy: a script ({who}) lowers the Pip-Boy");
                if pip.opening() && !pip.live {
                    close.write(MenuInput(Command::Close));
                }
            }
        }
    }
}

/// Whether the scripts' menu `code` is a Pip-Boy code with no Pip-Boy on screen for it.
pub fn unshown(code: Option<u16>, phase: Phase, live: bool) -> bool {
    code.is_some_and(menus::is_pipboy) && phase == Phase::Down && !live
}

/// Seconds the scripts' Pip-Boy code has been open with the Pip-Boy down ([`drop_unshown`]).
#[derive(Resource, Default)]
pub struct UnshownHold(pub f32);

/// Close a Pip-Boy menu code the scripts hold with the Pip-Boy down for [`UNSHOWN_SECS`].
pub fn drop_unshown(real: Res<Time<Real>>, script: Option<ResMut<crate::script::ScriptState>>, pip: Res<PipBoy>, mut held: ResMut<UnshownHold>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    if !unshown(rt.game.menu, pip.phase, pip.live) {
        held.0 = 0.0;
        return;
    }
    held.0 += real.delta_secs();
    if held.0 >= UNSHOWN_SECS {
        let code = rt.game.menu.unwrap_or_default();
        warn!("pipboy: menu {code} is open for the scripts with no Pip-Boy on screen for {:.1} s: closed", held.0);
        rt.game.close_menu();
        held.0 = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_game::game::RunCtx;

    fn world() -> World {
        let mut world = World::new();
        world.insert_resource(crate::script::ScriptState::over_no_plugins());
        world.insert_resource(PipBoy::default());
        world.init_resource::<Messages<OpenInventory>>();
        world.init_resource::<Messages<MenuInput>>();
        world
    }

    fn run(world: &mut World, src: &str) {
        let mut state = world.resource_mut::<crate::script::ScriptState>();
        state.rt.as_mut().unwrap().game.run_query(&format!("Begin Function {{}}\n{src}\nEnd"), RunCtx::default()).unwrap();
    }

    fn menu(world: &World) -> Option<u16> {
        world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu
    }

    #[test]
    fn toggle_pipboy_raises_the_real_pipboy_on_the_page_asked_for() {
        let mut world = world();
        run(&mut world, "TogglePipBoy 1003");
        assert_eq!(menu(&world), Some(menus::STATS), "the code is open in the same frame");
        world.run_system_once(scripts_toggle).unwrap();
        assert_eq!(world.resource::<Messages<OpenInventory>>().len(), 1, "the Pip-Boy is asked for as Tab asks");
        assert_eq!(world.resource::<PipBoy>().open_at.map(|(p, _)| p), Some(Page::Stats));
        assert!(world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.pipboy_requests.is_empty());
    }

    #[test]
    fn a_scripts_tab_asked_for_with_the_pipboy_down_does_not_close_it() {
        // #10998: the mod's TapControl 14 in the frame of the player's own opening Tab.
        let mut app = App::new();
        app.insert_resource(crate::script::ScriptState::over_no_plugins())
            .insert_resource(PipBoy::default())
            .init_resource::<ScriptTab>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::menu::PromptKeys>()
            .init_resource::<crate::menu::ActiveMenu>()
            .init_resource::<super::super::repair::PipRepair>()
            .init_resource::<super::super::item_mod::PipItemMod>()
            .init_resource::<super::super::KeysTaken>()
            .add_message::<MenuInput>()
            .add_systems(First, turn_script_tab)
            .add_systems(Update, (note_script_tab, super::super::close_keys.run_if(|pip: Res<PipBoy>| pip.opening())).chain());
        let tap = |app: &mut App| run(app.world_mut(), "TapKey 15");
        // The engine's part of the next frame: the tap pressed (`crate::script_input`).
        let press = |app: &mut App| {
            let taps = std::mem::take(&mut app.world_mut().resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.input.taps);
            assert_eq!(taps, [TAB_CODE]);
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::Tab);
        };
        let closes = |app: &mut App| app.world_mut().resource_mut::<Messages<MenuInput>>().drain().count();

        tap(&mut app);
        app.update();
        app.world_mut().resource_mut::<PipBoy>().phase = Phase::Raising;
        press(&mut app);
        app.update();
        assert_eq!(closes(&mut app), 0, "asked for with the Pip-Boy down: it was to open it");

        // The player's own Tab in the frame after closes it.
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::Tab);
        app.update();
        assert_eq!(closes(&mut app), 1);

        // So does a script's tap asked for with the Pip-Boy up.
        app.world_mut().resource_mut::<PipBoy>().phase = Phase::Up;
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        tap(&mut app);
        app.update();
        press(&mut app);
        app.update();
        assert_eq!(closes(&mut app), 1);
    }

    #[test]
    fn a_pipboy_code_with_no_pipboy_on_screen_is_closed() {
        // Issue #5713: the Pip-Boy never came up for the scripts' 1002, which then held
        // every conversation.
        assert!(unshown(Some(menus::INVENTORY), Phase::Down, false));
        assert!(!unshown(Some(menus::INVENTORY), Phase::Up, false), "the Pip-Boy is up for it");
        assert!(!unshown(Some(menus::INVENTORY), Phase::Raising, false));
        assert!(!unshown(Some(menus::INVENTORY), Phase::Down, true), "the live glance holds no code");
        assert!(!unshown(Some(menus::MESSAGE), Phase::Down, false), "not a Pip-Boy code");
        assert!(!unshown(None, Phase::Down, false));

        let mut world = world();
        world.insert_resource(Time::<Real>::default());
        world.init_resource::<UnshownHold>();
        run(&mut world, "TogglePipBoy");
        assert_eq!(menu(&world), Some(menus::INVENTORY));
        // Down all along (the request refused): within the limit it stays, then it closes.
        let step = |world: &mut World, secs: f32| {
            world.resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(secs));
            world.run_system_once(drop_unshown).unwrap();
        };
        step(&mut world, 0.2);
        assert_eq!(menu(&world), Some(menus::INVENTORY));
        step(&mut world, 0.2);
        step(&mut world, 0.2);
        assert_eq!(menu(&world), None, "closed after {UNSHOWN_SECS} s with no Pip-Boy");
    }
}
