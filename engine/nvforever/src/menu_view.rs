//! The main menu draws no 3D (issue #4918).
//!
//! The game opens as a new game in Doc Mitchell's house with the main menu over it
//! (`nvf_play::main_menu`), held as under the pause menu. The menu's slideshow covers the
//! whole window, but the world camera went on drawing the house behind it every frame:
//! its depth prepass, sun shadow cascades, post-processing and the rest [observed: player
//! report R-5NDGPRFB, an RX 6700 XT at 73 % on the menu alone; changing Quality there
//! allocated the directional shadow maps, about 470 MiB in one second].
//!
//! While the menu is open, every active 3D camera is switched off and a 2D camera of the
//! window's draws the interface alone ([`MenuUiCamera`], the default UI camera then, since
//! the interface is otherwise drawn through the player's camera). From the frame after the menu closes the
//! 2D camera goes and the cameras switched off here are switched on again; a camera another
//! system switched on meanwhile (the water's reflection) is switched off again each frame,
//! so the menu holds them all [design]. Cameras that were already off (the Pip-Boy's, the
//! terminal's) are left as they are.
//!
//! **The handover waits for the interface's pipelines** (#8457). The interface is drawn with
//! a pipeline of its camera's own format, and the world's camera has another than the
//! menu's (`cover_audit.rs`); switched on before that pipeline was compiled, the world's
//! view went to the window with no interface over it, the intro film's black cover among
//! it: the room was seen before the film. So once the menu has closed, the menu's camera
//! stays and the 3D cameras stay off until the interface pipelines are ready
//! (`nvf_play::intro::CoverWatch::interface_ready`; they are asked for at start-up, so this
//! is the next frame unless New Game is chosen within moments of a first launch), at most
//! [`INTERFACE_WAIT_SECS`]. The film plays on the menu's camera meanwhile, and the opening's
//! pipeline gate is told the view is still off (`nvf_play::intro::Intro::view_still_off`).
//!
//! Log: `main menu: 3D view off (<n> cameras)`, `main menu: 3D view on again (<n> cameras)`,
//! and when it has to wait `main menu: the 3D view waits for the interface pipelines`, then
//! `main menu: interface pipelines ready after <s> s` or the warning `main menu: interface
//! pipelines not ready after <s> s; the 3D view comes on without them`.

use bevy::prelude::*;
use bevy::ui::IsDefaultUiCamera;

/// The 2D camera that draws the interface while the main menu is open.
#[derive(Component)]
pub struct MenuUiCamera;

/// A 3D camera switched off by the main menu, to be switched on when it closes.
#[derive(Component)]
pub struct MenuHeld;

/// Whether the main menu holds the 3D view now: while it is open.
pub fn holds_view(menu: Option<&nvf_play::main_menu::MainMenu>) -> bool {
    menu.is_some_and(|m| m.open)
}

/// The longest the closed menu keeps the 3D view off for the interface pipelines (module
/// notes) [engineering choice: they are three small pipelines asked for at start-up; a
/// material pipeline took 0.6 to 0.8 s on a first launch, `pipeline_disk_cache.rs`].
pub const INTERFACE_WAIT_SECS: f64 = 10.0;

/// The closed menu's handover to the world's cameras: since when it has waited for the
/// interface pipelines (real seconds), if it has.
#[derive(Resource, Default)]
pub struct Handover {
    waiting_since: Option<f64>,
}

/// What [`release`] reads to decide the handover.
type HandoverClock<'w> = (Option<Res<'w, Time<Real>>>, Option<Res<'w, bevy::diagnostic::FrameCount>>, Option<Res<'w, nvf_play::intro::CoverWatch>>, Option<ResMut<'w, nvf_play::intro::Intro>>);

/// The 3D cameras of the window (not the menu's interface camera).
type WorldCameras<'w, 's> = Query<'w, 's, (Entity, &'static mut Camera, Has<MenuHeld>), (With<Camera3d>, Without<MenuUiCamera>)>;
/// The 3D cameras the menu switched off.
type HeldCameras<'w, 's> = Query<'w, 's, (Entity, &'static mut Camera), (With<MenuHeld>, Without<MenuUiCamera>)>;

/// While the menu is open: the interface camera, and every active 3D camera off.
fn hold(
    mut commands: Commands,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    mut cameras: WorldCameras,
    ui: Query<(), With<MenuUiCamera>>,
    handover: Res<Handover>,
) {
    // Open, or closed and still waiting to hand the interface over (`release`).
    if !holds_view(menu.as_deref()) && handover.waiting_since.is_none() {
        return;
    }
    if ui.is_empty() {
        // Above every other camera of the window, clearing to black under the menu.
        commands.spawn((Camera2d, Camera { order: 1000, clear_color: ClearColorConfig::Custom(Color::BLACK), ..default() }, IsDefaultUiCamera, MenuUiCamera, Name::new("Main menu interface camera")));
    }
    let mut n = 0;
    for (e, mut cam, held) in &mut cameras {
        if cam.is_active {
            cam.is_active = false;
            if !held {
                commands.entity(e).insert(MenuHeld);
                n += 1;
            }
        }
    }
    if n > 0 {
        info!("main menu: 3D view off ({n} cameras)");
    }
}

/// Once the menu has closed: the held cameras on again and the interface camera gone. In
/// `First`, so the frame's PostUpdate works out the cameras' views (the sun's shadow
/// cascades among them) before they are drawn: switched on after it, bevy_pbr found no
/// cascades for the view and stopped [observed: smoke script-runner-menu, 2026-11-28].
fn release(
    mut commands: Commands,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    mut cameras: HeldCameras,
    ui: Query<Entity, With<MenuUiCamera>>,
    mut handover: ResMut<Handover>,
    (real, frame, watch, mut intro): HandoverClock,
) {
    if holds_view(menu.as_deref()) || ui.is_empty() {
        handover.waiting_since = None;
        return;
    }
    // The world's view comes on only once its interface can be drawn over it (module notes).
    let now = real.map_or(0.0, |t| t.elapsed_secs_f64());
    if watch.is_some_and(|w| !w.interface_ready()) {
        let since = *handover.waiting_since.get_or_insert_with(|| {
            info!("main menu: the 3D view waits for the interface pipelines");
            now
        });
        if now - since < INTERFACE_WAIT_SECS {
            if let (Some(intro), Some(frame)) = (intro.as_mut(), frame) {
                intro.view_still_off(frame.0);
            }
            return;
        }
        warn!("main menu: interface pipelines not ready after {:.1} s; the 3D view comes on without them", now - since);
    } else if let Some(since) = handover.waiting_since {
        info!("main menu: interface pipelines ready after {:.2} s", now - since);
    }
    handover.waiting_since = None;
    for e in &ui {
        commands.entity(e).despawn();
    }
    let mut n = 0;
    for (e, mut cam) in &mut cameras {
        cam.is_active = true;
        commands.entity(e).remove::<MenuHeld>();
        n += 1;
    }
    info!("main menu: 3D view on again ({n} cameras)");
}

pub struct MenuViewPlugin;

impl Plugin for MenuViewPlugin {
    fn build(&self, app: &mut App) {
        // Held in Last: after every system of the frame that switches a camera on (the
        // reflection's in PostUpdate), before the frame is drawn.
        app.init_resource::<Handover>().add_systems(First, release).add_systems(Last, hold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(open: bool) -> App {
        let mut app = App::new();
        let mut menu = nvf_play::main_menu::MainMenu::default();
        menu.open = open;
        app.insert_resource(menu).add_plugins(MenuViewPlugin);
        app
    }

    #[test]
    fn the_open_menu_switches_the_3d_view_off_and_back_on() {
        let mut app = app(true);
        let world_cam = app.world_mut().spawn((Camera3d::default(), Camera::default())).id();
        let off_cam = app.world_mut().spawn((Camera3d::default(), Camera { is_active: false, ..default() })).id();
        app.update();
        app.update();
        assert!(!app.world().get::<Camera>(world_cam).unwrap().is_active);
        let mut ui = app.world_mut().query_filtered::<Entity, With<MenuUiCamera>>();
        assert_eq!(ui.iter(app.world()).count(), 1, "one interface camera");
        // Something switches the world camera on while the menu is open: off again.
        app.world_mut().get_mut::<Camera>(world_cam).unwrap().is_active = true;
        app.update();
        assert!(!app.world().get::<Camera>(world_cam).unwrap().is_active);
        // New Game: the menu closes.
        app.world_mut().resource_mut::<nvf_play::main_menu::MainMenu>().open = false;
        app.update();
        assert!(app.world().get::<Camera>(world_cam).unwrap().is_active, "on again at the start of the next frame");
        assert!(!app.world().get::<Camera>(off_cam).unwrap().is_active, "a camera that was off stays off");
        assert_eq!(ui.iter(app.world()).count(), 0, "the interface camera is gone");
    }

    #[test]
    fn the_closed_menu_keeps_the_view_off_until_the_interface_pipelines_are_ready() {
        let mut app = app(true);
        let watch = nvf_play::intro::CoverWatch::default();
        app.insert_resource(watch.clone());
        let world_cam = app.world_mut().spawn((Camera3d::default(), Camera::default())).id();
        app.update();
        let mut ui = app.world_mut().query_filtered::<Entity, With<MenuUiCamera>>();
        // New Game with the world camera's interface pipeline still compiling.
        app.world_mut().resource_mut::<nvf_play::main_menu::MainMenu>().open = false;
        for _ in 0..5 {
            app.update();
            assert!(!app.world().get::<Camera>(world_cam).unwrap().is_active, "the world's view would be drawn with no interface over it");
            assert_eq!(ui.iter(app.world()).count(), 1, "the menu's camera goes on drawing the interface");
        }
        // Something switches the world camera on meanwhile: off again, as under the open menu.
        app.world_mut().get_mut::<Camera>(world_cam).unwrap().is_active = true;
        app.update();
        assert!(!app.world().get::<Camera>(world_cam).unwrap().is_active);
        watch.set_interface_ready(true);
        app.update();
        assert!(app.world().get::<Camera>(world_cam).unwrap().is_active, "ready: on at the start of the next frame");
        assert_eq!(ui.iter(app.world()).count(), 0);
    }

    #[test]
    fn no_menu_leaves_the_view_alone() {
        let mut app = App::new();
        app.add_plugins(MenuViewPlugin);
        let cam = app.world_mut().spawn((Camera3d::default(), Camera::default())).id();
        app.update();
        assert!(app.world().get::<Camera>(cam).unwrap().is_active);
    }
}
