use super::*;
use bevy::ecs::system::SystemState;
use fnv_ui::MemSource;

fn with_fonts(test: impl FnOnce(&mut FontKit<'_>)) {
    let mut world = World::new();
    let mut fonts = TileFonts::default();
    for (number, height) in [(1, 20.0), (2, 30.0)] {
        fonts.faces.insert(number, Face {
            font: plain_font(height, 10.0),
            image: Some((Handle::default(), Vec2::ONE)),
            vector: None,
        });
    }
    world.insert_resource(fonts);
    world.init_resource::<Assets<Image>>();
    let mut state = SystemState::<FontKit>::new(&mut world);
    test(&mut state.get_mut(&mut world).unwrap());
}

fn hud() -> (Ui, MemSource) {
    let source = MemSource::default().with("hud.xml", r#"
        <menu name="HUDMainMenu"><text name="Vanilla"><string>Stock</string><font>1</font></text></menu>
    "#);
    let mut ui = Ui::new();
    ui.load_menu(&source, "hud.xml").unwrap();
    (ui, source)
}

fn dimension(ui: &Ui, text: &str, dimension: &str) -> Option<f64> {
    ui.get_float(&format!("HUDMainMenu/{text}/{dimension}"))
}

#[test]
fn publishes_missing_axes_before_sibling_evaluation() {
    let (mut ui, source) = hud();
    assert!(ui.inject_text(&source, HUD_MENU, r#"
        <text name="Both"><string>ABC</string><font>1</font></text>
        <text name="Width"><string>ABC</string><font>1</font><width><copy>99</copy></width></text>
        <text name="Height"><string>ABC</string><font>1</font><height><copy>88</copy></height></text>
        <text name="Authored"><string>ABC</string><width><copy>77</copy></width><height>66</height></text>
        <rect name="Frame"><height><copy src="sibling(Both)" trait="height"/></height></rect>
    "#));
    ui.update();
    let authored = [("Width", "width"), ("Height", "height"), ("Authored", "width"), ("Authored", "height")].map(|(name, axis)| {
        let tile = ui.find_tile(&format!("HUDMainMenu/{name}")).unwrap();
        (tile, axis, ui.trait_write_serial(tile, axis).unwrap())
    });
    with_fonts(|kit| kit.write_widths(&mut ui));
    ui.update();
    for (tile, axis, serial) in authored {
        assert_eq!(ui.trait_write_serial(tile, axis), Some(serial));
    }
    for (tile, width, height) in [
        ("Both", 30.0, 20.0),
        ("Width", 99.0, 20.0),
        ("Height", 30.0, 88.0),
        ("Authored", 77.0, 66.0),
    ] {
        assert_eq!(dimension(&ui, tile, "width"), Some(width), "{tile}");
        assert_eq!(dimension(&ui, tile, "height"), Some(height), "{tile}");
    }
    assert_eq!(dimension(&ui, "Frame", "height"), Some(20.0));
    assert_eq!(dimension(&ui, "Vanilla", "height"), None);
}

#[test]
fn remeasures_string_font_and_wrap_changes_and_clears_empty_text() {
    let (mut ui, source) = hud();
    assert!(ui.inject_text(&source, HUD_MENU, r#"
        <text name="Words"><string>AAA</string><font>1</font><wrapwidth>100</wrapwidth></text>
    "#));
    ui.update();
    let tile = ui.find_tile("HUDMainMenu/Words").unwrap();
    with_fonts(|kit| {
        kit.write_widths(&mut ui);
        let initial = dimension(&ui, "Words", "height").unwrap();
        ui.set_trait_str(tile, "string", "AAA\nAAA");
        kit.write_widths(&mut ui);
        let multiline = dimension(&ui, "Words", "height").unwrap();
        assert!(multiline > initial);
        ui.set_trait(tile, "font", Value::Num(2.0));
        kit.write_widths(&mut ui);
        let larger_font = dimension(&ui, "Words", "height").unwrap();
        assert!(larger_font > multiline);
        ui.set_trait_str(tile, "string", "AAA AAA AAA");
        kit.write_widths(&mut ui);
        let unwrapped = dimension(&ui, "Words", "height").unwrap();
        ui.set_trait(tile, "wrapwidth", Value::Num(35.0));
        kit.write_widths(&mut ui);
        assert!(dimension(&ui, "Words", "height").unwrap() > unwrapped);
        ui.set_trait_str(tile, "string", "");
        kit.write_widths(&mut ui);
        assert_eq!(dimension(&ui, "Words", "height"), Some(0.0));
        assert_eq!(dimension(&ui, "Words", "width"), Some(0.0));
    });
}

#[test]
fn stock_hud_does_not_publish_text_height() {
    let (mut ui, _) = hud();
    assert!(!ui.has_mod_added_tiles(ui.menu(HUD_MENU).unwrap()));
    with_fonts(|kit| {
        kit.write_widths(&mut ui);
        let writes = ui.trait_write_counts();
        kit.settle_after_scripts(&mut ui);
        assert_eq!(ui.trait_write_counts(), writes);
    });
    assert_eq!(dimension(&ui, "Vanilla", "height"), None);
}

#[test]
fn same_value_writes_relinquish_both_injected_dimensions() {
    let (mut ui, source) = hud();
    assert!(ui.inject_text(&source, HUD_MENU, r#"
        <rect name="Overlay"><text name="Words"><string>AAA</string><font>1</font></text></rect>
    "#));
    ui.update();
    let text = "Overlay/Words";
    let path = "HUDMainMenu/Overlay/Words";
    with_fonts(|kit| {
        kit.write_widths(&mut ui);
        let width = dimension(&ui, text, "width").unwrap();
        let height = dimension(&ui, text, "height").unwrap();
        assert!(ui.set_float(&format!("{path}/width"), width));
        assert!(ui.set_string(&format!("{path}/string"), "AAAA\nAAAA"));
        kit.write_widths(&mut ui);
        assert_eq!(dimension(&ui, text, "width"), Some(width));
        let larger = dimension(&ui, text, "height").unwrap();
        assert!(larger > height);

        assert!(ui.set_float(&format!("{path}/height"), larger));
        assert!(ui.set_string(&format!("{path}/string"), ""));
        kit.write_widths(&mut ui);
        assert_eq!(dimension(&ui, text, "height"), Some(larger));
        assert_eq!(dimension(&ui, text, "width"), Some(width));
    });
}

#[test]
fn injected_heading_inherits_clipping_through_a_wrapper() {
    let (mut ui, source) = hud();
    assert!(ui.inject_text(&source, HUD_MENU, r#"
        <rect name="Clip"><clips>&true;</clips>
            <rect name="Wrapper"><text name="Heading"><string>ABC</string><font>1</font>
                <y><copy src="me()" trait="height"/><div>-2</div></y>
            </text></rect>
        </rect>
    "#));
    ui.update();
    with_fonts(|kit| kit.write_widths(&mut ui));
    ui.update();
    let heading = "Clip/Wrapper/Heading";
    assert_eq!(dimension(&ui, heading, "width"), Some(30.0));
    assert_eq!(dimension(&ui, heading, "height"), None);
    assert_eq!(dimension(&ui, heading, "y"), Some(0.0));
}

#[test]
fn post_script_settle_reconciles_injected_heading_before_draw() {
    let (mut ui, source) = hud();
    assert!(ui.inject_text(&source, HUD_MENU, r#"
        <rect name="Clip"><_clip>0</_clip><clips><copy src="me()" trait="_clip"/></clips><rect name="Wrapper">
            <text name="Auto"><string>ABC</string><font>1</font>
                <y><copy src="me()" trait="height"/><div>-2</div></y>
            </text>
            <text name="Same"><string>ABC</string><font>1</font></text>
            <text name="Different"><string>ABC</string><font>1</font></text>
        </rect></rect>
    "#));
    let heading = "Clip/Wrapper/Auto";
    let scripted = [
        (ui.find_tile("HUDMainMenu/Clip/Wrapper/Same").unwrap(), 20.0),
        (ui.find_tile("HUDMainMenu/Clip/Wrapper/Different").unwrap(), 61.0),
    ];
    with_fonts(|kit| {
        ui.update();
        // Pre-script write, then script mutations, then the production settle used before draw.
        kit.write_widths(&mut ui);
        assert_eq!(dimension(&ui, heading, "height"), Some(20.0));
        let auto = ui.find_tile("HUDMainMenu/Clip/Wrapper/Auto").unwrap();
        let engine_serial = ui.trait_write_serial(auto, "height").unwrap();
        let script_writes = scripted.map(|(tile, value)| {
            let before = ui.trait_write_serial(tile, "height").unwrap();
            assert_eq!(ui.tile(tile).get("height").map(Value::num), Some(20.0));
            let path = format!("{}/height", ui.path_of(tile));
            assert!(ui.set_counted(&path, fnv_ui::Count::FromFirst, Value::Num(value)));
            let after = ui.trait_write_serial(tile, "height").unwrap();
            assert_ne!(before, after);
            (tile, value, after)
        });

        for (clips, height, y) in [(1.0, None, 0.0), (0.0, Some(20.0), -10.0)] {
            assert!(ui.set_counted("HUDMainMenu/Clip/_clip", fnv_ui::Count::FromFirst, Value::Num(clips)));
            kit.settle_after_scripts(&mut ui);
            assert_eq!(dimension(&ui, heading, "width"), Some(30.0));
            assert_eq!(dimension(&ui, heading, "height"), height);
            assert_eq!(dimension(&ui, heading, "y"), Some(y));
            for (tile, value, serial) in script_writes {
                assert_eq!(ui.tile(tile).get("height").map(Value::num), Some(value));
                assert_eq!(ui.trait_write_serial(tile, "height"), Some(serial));
            }
            // The next frame's pre-script write still sees the current clipping state.
            kit.write_widths(&mut ui);
        }
        assert_ne!(ui.trait_write_serial(auto, "height"), Some(engine_serial));
        let writes = ui.trait_write_counts();
        kit.settle_after_scripts(&mut ui);
        assert_eq!(ui.trait_write_counts(), writes);
    });
}

#[test]
fn globals_samples_publish_font_height_and_preserve_authored_height() {
    let source = MemSource::default()
        .with(
            r"menus\globals.xml",
            r#"<rect name="Strings">
                <text name="font2"><string>A</string><font>2</font><visible>0</visible></text>
                <text name="authored"><string>A</string><font>2</font><height>77</height><visible>0</visible></text>
                <_SampleFontH_2><copy src="child(font2)" trait="height"/></_SampleFontH_2>
                <_SampleFontW_2><copy src="child(font2)" trait="width"/></_SampleFontW_2>
            </rect>"#,
        )
        .with(
            "stats.xml",
            r#"<menu name="StatsMenu">
                <rect name="Card">
                    <font>2</font>
                    <height>
                        <copy src="me" trait="font"/>
                        <copy src="globals" trait="_SampleFontH_"/>
                        <add>18</add>
                    </height>
                </rect>
            </menu>"#,
        );
    let mut ui = Ui::new();
    assert!(ui.load_globals(&source));
    ui.load_menu(&source, "stats.xml").unwrap();
    ui.update();
    assert_eq!(ui.get_float("StatsMenu/Card/height"), Some(18.0), "before font measurement");

    with_fonts(|kit| {
        kit.write_globals_widths(&mut ui);
        ui.update();
        assert_eq!(ui.get_float("globals()/font2/width"), Some(10.0));
        assert_eq!(ui.get_float("globals()/font2/height"), Some(30.0));
        assert_eq!(ui.get_float("globals()/_SampleFontH_2"), Some(30.0));
        assert_eq!(ui.get_float("StatsMenu/Card/height"), Some(48.0), "card height includes measured font height");
        assert_eq!(ui.get_float("globals()/authored/width"), Some(10.0));
        assert_eq!(ui.get_float("globals()/authored/height"), Some(77.0), "authored height stays untouched");

        // Second pass with unchanged inputs must be a no-op.
        let writes = ui.trait_write_counts();
        kit.write_globals_widths(&mut ui);
        assert_eq!(ui.trait_write_counts(), writes);
    });
}
