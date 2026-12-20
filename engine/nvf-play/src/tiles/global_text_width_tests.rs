use super::*;
use crate::interface::font_tex_tests::{
    OwnedFontFiles, synthetic_fnt, synthetic_fnt_sized, synthetic_tex,
};
use fnv_game::game::menus::STATS;
use fnv_ui::{MemSource, TileId};

fn globals_width_app() -> (App, OwnedFontFiles) {
    let files = OwnedFontFiles::new(&[
        ("glow_monofonto_large.fnt", synthetic_fnt("WideA")),
        ("WideA.tex", synthetic_tex(4, 2, [255; 4])),
        (
            "monofonto_large.fnt",
            synthetic_fnt_sized("WiderA", 31.0, 24.0, 18.0),
        ),
        ("WiderA.tex", synthetic_tex(4, 2, [255; 4])),
    ]);
    let source = MemSource::default()
        .with(r"menus\globals.xml", r#"
            <rect name="Globals">
                <text name="Sample"><visible>0</visible><font>1</font><string>A</string></text>
                <text name="Fixed"><width>18</width><font>1</font><string>A</string></text>
                <text name="Computed"><width><copy>8</copy><add>9</add></width><font>1</font><string>A</string></text>
                <_ModifierGap><copy src="child(Sample)" trait="width"/></_ModifierGap>
            </rect>"#)
        .with(r"menus\main\hud_main_menu.xml", r#"<menu name="HUDMainMenu"><rect name="Stock"/></menu>"#)
        .with(r"menus\main\stats_menu.xml", r#"
            <menu name="StatsMenu">
                <text name="Modifier">
                    <x><copy>100</copy><sub><copy src="globals()" trait="_ModifierGap"/><mul>2</mul></sub></x>
                </text>
            </menu>"#);
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    ui_loading::load(
        game,
        Box::new(source),
        [
            r"menus\main\hud_main_menu.xml".into(),
            r"menus\main\stats_menu.xml".into(),
        ],
    );
    game.menu = Some(STATS);
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(files.data())
        .insert_resource(State::new(PlayState::Playing))
        .insert_resource(crate::sim::SimState::over_placed([]))
        .insert_resource(vanilla::TileMenus {
            stats: true,
            ..Default::default()
        })
        .init_resource::<Time>()
        .init_resource::<Time<Real>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<draw::TileFonts>()
        .init_resource::<crate::pause::ModsEntry>()
        .init_resource::<input::WaitSliderCheck>()
        .init_resource::<TutorialScrollCheck>()
        .init_resource::<container_menu::ContainerTiles>()
        .init_resource::<barter_menu::BarterTiles>()
        .init_resource::<recipe_menu::RecipeTiles>()
        .init_resource::<trait_menu::TraitTiles>()
        .init_resource::<tag_menu::TagTiles>()
        .add_systems(Update, (write, update).chain());
    (app, files)
}

fn global(ui: &fnv_ui::Ui, name: &str) -> TileId {
    ui.tile(ui.globals())
        .children
        .iter()
        .copied()
        .find(|&id| ui.tile(id).name == name)
        .unwrap()
}

#[test]
fn stock_hud_defers_while_stats_gets_measured_globals_font_widths() {
    let (mut app, _files) = globals_width_app();
    let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    let ui = &game.ui_tree;
    let hud = ui.menu(draw::HUD_MENU).expect("stock HUD loaded");
    assert!(!ui.has_mod_added_tiles(hud));
    assert!(ui.menu(stats_menu::STATS_MENU).is_some());
    assert!(!game.ui_used);
    assert_eq!(ui.get_float("StatsMenu/Modifier/x"), Some(100.0));
    app.update();

    let game = &app
        .world()
        .resource::<ScriptState>()
        .rt
        .as_ref()
        .unwrap()
        .game;
    let ui = &game.ui_tree;
    assert!(
        game.ui_hud_pending.is_some(),
        "the stock HUD must take the deferral path"
    );
    assert!(!game.ui_used);
    let sample = global(ui, "Sample");
    let width = |ui: &fnv_ui::Ui, id| ui.tile(id).get("width").map(Value::num).unwrap();
    let first_width = width(ui, sample);
    assert!(first_width > 0.0);
    assert_eq!(
        ui.get_float("StatsMenu/Modifier/x"),
        Some(100.0 - 2.0 * first_width)
    );
    assert_eq!(width(ui, global(ui, "Fixed")), 18.0);
    assert_eq!(width(ui, global(ui, "Computed")), 17.0);

    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let ui = &mut script.rt.as_mut().unwrap().game.ui_tree;
        let extra = MemSource::default().with("other.xml", "<menu name='Other'/>");
        ui.load_menu(&extra, "other.xml").unwrap();
        ui.set_trait(sample, "font", Value::Num(2.0));
    }
    app.update();
    let ui = &app
        .world()
        .resource::<ScriptState>()
        .rt
        .as_ref()
        .unwrap()
        .game
        .ui_tree;
    let second_width = width(ui, sample);
    assert!(second_width > first_width);
    assert_eq!(
        ui.get_float("StatsMenu/Modifier/x"),
        Some(100.0 - 2.0 * second_width)
    );
    assert_eq!(width(ui, global(ui, "Fixed")), 18.0);
    assert_eq!(width(ui, global(ui, "Computed")), 17.0);
}

#[test]
fn explicit_globals_width_survives_later_font_and_text_changes() {
    let (mut app, _files) = globals_width_app();
    app.update();
    let (sample, explicit_width, explicit_serial) = {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let ui = &mut script.rt.as_mut().unwrap().game.ui_tree;
        let sample = global(ui, "Sample");
        let width = ui.tile(sample).get("width").unwrap().num();
        let measured_serial = ui.trait_write_serial(sample, "width");
        ui.set_trait(sample, "width", Value::Num(width));
        let explicit_serial = ui.trait_write_serial(sample, "width");
        assert_ne!(explicit_serial, measured_serial);
        (sample, width, explicit_serial)
    };

    for (trait_name, value) in [("font", Value::Num(2.0)), ("string", Value::Str("AA".into()))] {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let ui = &mut script.rt.as_mut().unwrap().game.ui_tree;
        ui.set_trait(sample, trait_name, value);
        app.update();

        let ui = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.ui_tree;
        assert_eq!(ui.trait_write_serial(sample, "width"), explicit_serial);
        assert_eq!(ui.tile(sample).get("width").map(Value::num), Some(explicit_width));
        assert_eq!(ui.get_float("StatsMenu/Modifier/x"), Some(100.0 - 2.0 * explicit_width));
    }
}
