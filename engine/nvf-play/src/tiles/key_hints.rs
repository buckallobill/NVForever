//! The key beside a button's words (`PCShortcutLabel`) on the pages drawn from the game's menu
//! files. The file hides it while `globals()` says a controller is connected
//! ([`super::HAS_CONTROLLER`]) and keeps the stock button picture for it. NVForever writes the
//! key or the button's name of the device in use to `_PCButtonText`, whatever is connected, and
//! does not draw the picture, so neither stood there from the first controller on (#11231).
//!
//! Test aid: `NVF_PLAY_TEST_TILE_KEYS=<seconds>,…` (the world aids' clock) says at each time which
//! keys show, as `tiles: keys shown: StatsMenu (1) Words S), …` ([`shown`]), since a page's own
//! line names the key it wrote whether the tile with it shows or not.

use super::stats_menu::find_named;
use fnv_ui::expr::{Arg, Op};
use fnv_ui::{TileId, Ui, Value};
use bevy::prelude::*;

pub(super) const LABEL: &str = "PCShortcutLabel";
pub(super) const PICTURE: &str = "xbox_button";

/// Whether one of `ops` reads the trait `from` of another tile.
fn reads(ui: &Ui, tile: TileId, ops: &[Op], from: (TileId, &str)) -> bool {
    ops.iter().any(|op| match &op.arg {
        Arg::Ref { src, name } => name.eq_ignore_ascii_case(from.1) && ui.resolve(tile, src) == Some(from.0),
        Arg::Seq(ops) => reads(ui, tile, ops, from),
        Arg::None | Arg::Const(_) => false,
    })
}

fn redirect(ui: &Ui, tile: TileId, ops: &mut [Op], from: (TileId, &str), to: &Arg) {
    for op in ops {
        match &mut op.arg {
            Arg::Ref { src, name } if name.eq_ignore_ascii_case(from.1) && ui.resolve(tile, src) == Some(from.0) => op.arg = to.clone(),
            Arg::Seq(ops) => redirect(ui, tile, ops, from, to),
            _ => {}
        }
    }
}

/// Make the trait `name` of `tile` read `to` where its file reads the trait `from`; whether it
/// did. The rest of the file's expression stays.
pub(super) fn read_instead(ui: &mut Ui, tile: TileId, name: &str, from: (TileId, &str), to: &Arg) -> bool {
    let Some(index) = ui.tile(tile).trait_index(name) else { return false };
    let Some(ops) = ui.tile(tile).traits[index].expr.as_ref() else { return false };
    if !reads(ui, tile, ops, from) {
        return false;
    }
    let mut ops = ops.clone();
    redirect(ui, tile, &mut ops, from, to);
    ui.set_trait_expr(tile, name, ops);
    true
}

/// Show `button`'s key whether a controller is connected or not, and the file's button picture
/// beside it never. Costs a look at the two tiles once it is done.
pub(super) fn show_key(ui: &mut Ui, button: TileId) {
    let controller = (ui.globals(), super::HAS_CONTROLLER);
    let none = Arg::Const(Value::Num(0.0));
    let Some(label) = find_named(ui, button, LABEL) else { return };
    if read_instead(ui, label, "visible", controller, &none) {
        if let Some(picture) = find_named(ui, button, PICTURE) {
            read_instead(ui, picture, "visible", controller, &none);
        }
    }
}

/// [`show_key`] for the button at `path`, if there is one.
pub(super) fn show_key_at(ui: &mut Ui, path: &str) {
    if let Some(button) = ui.find_tile(path) {
        show_key(ui, button);
    }
}

/// The keys of `menu` that show (and every tile above them), each after its button's words.
fn shown(ui: &Ui, menu: TileId) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![menu];
    while let Some(t) = stack.pop() {
        let tile = ui.tile(t);
        if !tile.live || !tile.get("visible").is_none_or(Value::truthy) {
            continue;
        }
        if tile.name.eq_ignore_ascii_case(LABEL) {
            let string = |t: TileId| ui.tile(t).get("string").map(|v| v.text().trim().to_string()).unwrap_or_default();
            let words = tile.parent.and_then(|b| find_named(ui, b, "button_text")).map(string).unwrap_or_default();
            let key = string(t);
            if !key.is_empty() {
                out.push(format!("{words} {key}").trim().to_string());
            }
        }
        stack.extend(tile.children.iter().rev().copied());
    }
    out
}

/// The times of `NVF_PLAY_TEST_TILE_KEYS`, those still to come.
#[derive(Resource)]
pub(super) struct TellAt(Vec<f32>);

pub(super) fn tell_at() -> Option<TellAt> {
    let times: Vec<f32> = std::env::var("NVF_PLAY_TEST_TILE_KEYS").ok()?.split(',').filter_map(|t| t.trim().parse().ok()).collect();
    (!times.is_empty()).then_some(TellAt(times))
}

/// The aid's lines, after every page's settling.
pub(super) fn tell(time: crate::pause::AidTime, mut at: ResMut<TellAt>, script: Option<Res<crate::script::ScriptState>>) {
    let Some(now) = time.world_secs() else { return };
    let before = at.0.len();
    at.0.retain(|t| *t > now);
    if at.0.len() == before {
        return;
    }
    let Some(ui) = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game.ui_tree) else { return };
    for menu in ui.menus() {
        let keys = shown(ui, menu);
        if !keys.is_empty() {
            info!("tiles: keys shown: {} {}", ui.tile(menu).name, keys.join(", "));
        }
    }
}

/// A button's two tiles as the stock prefab has them, for the pages' fixtures (made-up layout).
#[cfg(test)]
pub(super) const FIXTURE: &str = r#"<text name="PCShortcutLabel">
    <visible><copy src="globals()" trait="_Has360Controller"/><eq>0</eq><and src="parent()" trait="_PCButtonText"/></visible>
    <string><copy src="parent()" trait="_PCButtonText"/></string>
</text><image name="xbox_button"><visible><copy src="globals()" trait="_Has360Controller"/></visible></image>"#;

/// That `button` shows `keys`' entry for the device and no picture, over several changes of the
/// device, with a controller connected and without; `write` is the page's pass.
#[cfg(test)]
pub(super) fn assert_follows(ui: &mut Ui, button: impl Fn(&Ui) -> TileId, keys: [&str; 2], mut write: impl FnMut(&mut Ui, usize)) {
    let globals = ui.globals();
    for (turn, (device, connected)) in [(0, 0.0), (1, 1.0), (0, 1.0), (1, 1.0), (0, 0.0), (1, 0.0), (0, 1.0)].into_iter().enumerate() {
        ui.set_trait(globals, super::HAS_CONTROLLER, Value::Num(connected));
        write(ui, device);
        ui.update();
        let button = button(ui);
        let (label, picture) = (find_named(ui, button, LABEL).unwrap(), find_named(ui, button, PICTURE).unwrap());
        let on = |t: TileId| ui.tile(t).get("visible").is_some_and(|v| v.num() != 0.0);
        let what = format!("{}, turn {turn}", ui.tile(button).name);
        assert!(on(label), "{what}: the key shows");
        assert_eq!(ui.tile(label).get("string").unwrap().text(), keys[device], "{what}");
        assert!(!on(picture), "{what}: no picture");
    }
}

/// `xml` with [`FIXTURE`] as the two tiles of each button that has an empty [`LABEL`].
#[cfg(test)]
pub(super) fn with_keys(xml: &str) -> String {
    let empty = r#"<text name="PCShortcutLabel"/>"#;
    assert!(xml.contains(empty));
    xml.replace(empty, FIXTURE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_ui::MemSource;

    /// #11231: without the change the key goes with the first controller and stays away with
    /// the keyboard while the controller is connected; a file's other conditions stay.
    #[test]
    fn only_the_controllers_part_of_the_files_rule_goes() {
        let xml = format!(r#"<menu name="M"><rect name="b"><_PCButtonText>K)</_PCButtonText>{FIXTURE}</rect></menu>"#);
        let mut ui = Ui::new();
        ui.load_menu(&MemSource::default().with("m.xml", &xml), "m.xml").unwrap();
        let (globals, button) = (ui.globals(), ui.find_tile("M/b").unwrap());
        ui.set_trait(globals, super::super::HAS_CONTROLLER, Value::Num(1.0));
        ui.update();
        let label = find_named(&ui, button, LABEL).unwrap();
        let on = |ui: &Ui| ui.tile(label).get("visible").unwrap().num() != 0.0;
        assert!(!on(&ui), "the file's own rule");
        for _ in 0..2 {
            show_key(&mut ui, button);
            ui.update();
            assert!(on(&ui));
            assert_eq!(shown(&ui, ui.menu("M").unwrap()), ["K)"], "the aid's line");
        }
        ui.set_trait(button, "_PCButtonText", Value::Str(String::new()));
        ui.update();
        assert!(!on(&ui), "no key, no label");
        assert!(shown(&ui, ui.menu("M").unwrap()).is_empty());
    }

    /// The trader's and the container's own systems with a menu open and its model at rest:
    /// a change of the device alone writes the keys anew, connected controller or not.
    #[test]
    fn a_change_of_device_alone_reaches_the_trader_and_the_container() {
        use crate::menu::model::{MenuModel, Mode};
        use crate::pad::Labels;
        use crate::script::{ScriptState, MENU_BARTER, MENU_CONTAINER};
        use crate::tiles::{barter_menu, container_menu, draw, vanilla, write_container, HAS_CONTROLLER};
        use fnv_sim::FormId;

        for barter in [false, true] {
            let _own = crate::pad::labels_at(Labels::Keys);
            let other = FormId(0x100);
            let (ui, code, mode) = if barter {
                (barter_menu::tests::fixture(|x| with_keys(&x)), MENU_BARTER, Mode::Barter(other))
            } else {
                (container_menu::tests::menu_with_keys(), MENU_CONTAINER, Mode::Container(other))
            };
            let mut script = ScriptState::over_no_plugins();
            let game = &mut script.rt.as_mut().unwrap().game;
            game.ui_files = Some(Box::new(MemSource::default()));
            game.ui_tree = ui;
            game.menu = Some(code);
            let mut app = App::new();
            // The labels are this thread's.
            app.edit_schedule(Update, |s| { s.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new()); });
            app.init_resource::<Assets<Image>>()
                .init_resource::<draw::TileFonts>()
                .init_resource::<container_menu::ContainerTiles>()
                .init_resource::<barter_menu::BarterTiles>()
                .insert_resource(vanilla::TileMenus { container: !barter, barter, ..Default::default() })
                .insert_resource(crate::menu::ActiveMenu(Some(MenuModel::test_empty(mode))))
                .insert_resource(crate::sim::test_world::sim(vec![], vec![]))
                .insert_resource(script)
                .add_systems(Update, (write_container, barter_menu::write_system));
            app.update();
            let turns = [
                (Labels::Keys, 0.0, if barter { ["A)", "X)"] } else { ["R)", "E)"] }),
                (Labels::Xbox, 1.0, ["X)", "B)"]),
                (Labels::Keys, 1.0, if barter { ["A)", "X)"] } else { ["R)", "E)"] }),
                (Labels::Xbox, 1.0, ["X)", "B)"]),
            ];
            for (turn, (device, connected, keys)) in turns.into_iter().enumerate() {
                crate::pad::set_labels(device);
                let mut state = app.world_mut().resource_mut::<ScriptState>();
                let tree = &mut state.rt.as_mut().unwrap().game.ui_tree;
                let globals = tree.globals();
                tree.set_trait(globals, HAS_CONTROLLER, Value::Num(connected));
                app.update();
                let mut state = app.world_mut().resource_mut::<ScriptState>();
                let tree = &mut state.rt.as_mut().unwrap().game.ui_tree;
                tree.update();
                let menu = tree.menus().next().unwrap();
                let seen: Vec<String> = shown(tree, menu).iter().map(|k| k.rsplit(' ').next().unwrap().to_string()).collect();
                assert_eq!(seen, keys, "trader: {barter}, turn {turn}");
            }
        }
    }
}
