use super::*;
use crate::interface::font_tex_tests::{synthetic_fnt, synthetic_tex, OwnedFontFiles};
use bevy::ecs::system::RunSystemOnce;
use fnv_ui::MemSource;

#[test]
fn clipped_mod_row_reads_text_height_without_resizing_vanilla() {
    check_clipped_mod_row(Clipping::On);
}

#[test]
fn measured_row_height_refreshes_after_clipping_resumes() {
    check_clipped_mod_row(Clipping::Toggle);
}

#[test]
fn same_height_external_write_during_clip_off_preserves_authored_height() {
    check_clipped_mod_row(Clipping::ToggleWithExternalHeight);
}

#[derive(Clone, Copy, PartialEq)]
enum Clipping {
    On,
    Toggle,
    ToggleWithExternalHeight,
}

fn check_clipped_mod_row(clipping: Clipping) {
    let toggle_clipping = clipping != Clipping::On;
    let external_height = clipping == Clipping::ToggleWithExternalHeight;
    let files = OwnedFontFiles::new(&[
        ("glow_monofonto_large.fnt", synthetic_fnt("Glow_Monofonto_Large")),
        ("Glow_Monofonto_Large.Tex", synthetic_tex(4, 2, [255, 255, 255, 255])),
    ]);
    let src = MemSource::default().with(
        "hud.xml",
        r#"<menu name="HUDMainMenu">
            <text name="Vanilla"><string>A</string><font>1</font></text>
            <template name="row"><rect name="Row">
                <clips>&true;</clips><width>200</width>
                <height><copy src="child(Label)" trait="height"/><add>10</add></height>
                <text name="Label"><string>A</string><font>1</font></text>
                <text name="Authored"><string>A</string><font>1</font><height>15</height></text>
            </rect></template>
        </menu>"#,
    );
    let make_ui = move || {
        let mut ui = Ui::new();
        ui.load_menu(&src, "hud.xml").unwrap();
        ui.add_from_template(&src, "HUDMainMenu", "row", None).unwrap();
        ui.update();
        ui
    };
    let mut ui = make_ui();
    assert!(ui.inject_text(&MemSource::default(), "HUDMainMenu", r#"<rect name="Frame"><clips>&true;</clips>
        <text name="Heading"><string>A</string><font>1</font>
            <y><copy src="me()" trait="height"/><div>-2</div></y>
        </text></rect>"#));
    ui.update();
    let row = "HUDMainMenu/Row";
    let label = "HUDMainMenu/Row/Label";
    assert_eq!(ui.get_float(&format!("{row}/height")), Some(10.0));

    let mut world = World::new();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<TileFonts>();
    world.insert_resource(files.data());
    world.run_system_once(move |mut kit: FontKit| {
        kit.write_widths(&mut ui);
        ui.update();
        assert_eq!(ui.get_float("HUDMainMenu/Frame/Heading/height"), None);
        assert_eq!(ui.get_float("HUDMainMenu/Frame/Heading/y"), Some(0.0));
        let first = ui.get_float(&format!("{label}/height")).unwrap();
        assert!(first > 0.0);
        assert_eq!(ui.get_float(&format!("{row}/height")), Some(first + 10.0));
        assert_eq!(ui.get_float("HUDMainMenu/Vanilla/height"), None);
        assert_eq!(ui.get_float("HUDMainMenu/Row/Authored/height"), Some(15.0));

        let clips = format!("{row}/clips");
        let clips_on = ui.get_float(&clips).unwrap();
        if toggle_clipping {
            assert!(ui.set_float(&clips, 0.0));
            ui.update();
            kit.write_widths(&mut ui);
            if external_height {
                // This uses the same setter as a script's SetUIFloat. The value
                // equals our measurement, but the write belongs to the script.
                assert!(ui.set_float(&format!("{label}/height"), first));
            }
        }
        ui.set_string(&format!("{label}/string"), "A\nA");
        ui.update();
        kit.write_widths(&mut ui);
        ui.update();
        if toggle_clipping {
            assert_eq!(ui.get_float(&format!("{label}/height")), Some(first));
            assert_eq!(ui.get_float(&format!("{row}/height")), Some(first + 10.0));
            ui.set_float(&clips, clips_on);
            ui.update();
            kit.write_widths(&mut ui);
            ui.update();
        }
        let second = ui.get_float(&format!("{label}/height")).unwrap();
        if external_height {
            assert_eq!(second, first);
        } else {
            assert!(second > first);
        }
        assert_eq!(ui.get_float(&format!("{row}/height")), Some(second + 10.0));

        // A new HUD can reuse tile IDs while the font resources stay alive.
        let mut replaced = make_ui();
        replaced.set_string(&format!("{label}/string"), "A\nA");
        replaced.update();
        kit.write_widths(&mut replaced);
        replaced.update();
        let replacement_height = replaced.get_float(&format!("{label}/height")).unwrap();
        assert!(replacement_height > first);
        assert_eq!(replaced.get_float(&format!("{row}/height")), Some(replacement_height + 10.0));
    }).unwrap();
}

/// A text a script adds by AddTileFromTemplate under no clip gets its height, and keeps up with
/// its string: JVO stands its distance text over its icon by that height.
#[test]
fn unclipped_runtime_text_reads_its_height_and_follows_its_string() {
    let files = OwnedFontFiles::new(&[
        ("glow_monofonto_large.fnt", synthetic_fnt("Glow_Monofonto_Large")),
        ("Glow_Monofonto_Large.Tex", synthetic_tex(4, 2, [255, 255, 255, 255])),
    ]);
    let src = MemSource::default().with(
        "hud.xml",
        r#"<menu name="HUDMainMenu">
            <template name="marker"><rect name="Marker">
                <text name="Distance"><string>A</string><font>1</font>
                    <y><copy src="me()" trait="height"/><mul>-1</mul></y></text>
                <text name="Authored"><string>A</string><font>1</font><height>15</height></text>
            </rect></template>
        </menu>"#,
    );
    let mut ui = Ui::new();
    ui.load_menu(&src, "hud.xml").unwrap();
    ui.add_from_template(&src, "HUDMainMenu", "marker", None).unwrap();
    ui.update();
    let mut world = World::new();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<TileFonts>();
    world.insert_resource(files.data());
    world.run_system_once(move |mut kit: FontKit| {
        let height = "HUDMainMenu/Marker/Distance/height";
        assert_eq!(ui.get_float(height), None);
        kit.write_widths(&mut ui);
        ui.update();
        let first = ui.get_float(height).expect("an unclipped runtime text has its height");
        assert!(first > 0.0);
        assert_eq!(ui.get_float("HUDMainMenu/Marker/Distance/y"), Some(-first), "a place computed from it moves");
        assert_eq!(ui.get_float("HUDMainMenu/Marker/Authored/height"), Some(15.0), "an authored height stays");
        ui.set_string("HUDMainMenu/Marker/Distance/string", "A\nA");
        ui.update();
        kit.write_widths(&mut ui);
        ui.update();
        assert!(ui.get_float(height).unwrap() > first, "a longer string reads a taller text");
    }).unwrap();
}

/// A template text measured under no clip loses its height when an ancestor starts to clip, as
/// injected text does, so a changed string cannot leave it out of date; it is measured again when
/// the clipping stops.
#[test]
fn unclipped_runtime_text_loses_its_height_when_an_ancestor_starts_to_clip() {
    let files = OwnedFontFiles::new(&[
        ("glow_monofonto_large.fnt", synthetic_fnt("Glow_Monofonto_Large")),
        ("Glow_Monofonto_Large.Tex", synthetic_tex(4, 2, [255, 255, 255, 255])),
    ]);
    let src = MemSource::default().with(
        "hud.xml",
        r#"<menu name="HUDMainMenu">
            <template name="marker"><rect name="Outer"><clips>0</clips><rect name="Inner">
                <text name="Label"><string>A</string><font>1</font></text>
            </rect></rect></template>
        </menu>"#,
    );
    let mut ui = Ui::new();
    ui.load_menu(&src, "hud.xml").unwrap();
    ui.add_from_template(&src, "HUDMainMenu", "marker", None).unwrap();
    ui.update();
    let mut world = World::new();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<TileFonts>();
    world.insert_resource(files.data());
    world.run_system_once(move |mut kit: FontKit| {
        let height = "HUDMainMenu/Outer/Inner/Label/height";
        let clips = "HUDMainMenu/Outer/clips";
        kit.write_widths(&mut ui);
        ui.update();
        assert!(ui.get_float(height).is_some_and(|h| h > 0.0), "measured while nothing clips");
        ui.set_float(clips, 1.0);
        ui.set_string("HUDMainMenu/Outer/Inner/Label/string", "A\nA");
        ui.update();
        kit.write_widths(&mut ui);
        ui.update();
        assert_eq!(ui.get_float(height), None, "an ancestor clips now: the height is let go");
        ui.set_float(clips, 0.0);
        ui.update();
        kit.write_widths(&mut ui);
        ui.update();
        assert!(ui.get_float(height).is_some_and(|h| h > 0.0), "measured again when the clipping stops");
    }).unwrap();
}