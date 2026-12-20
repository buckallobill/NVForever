use super::ui_functions::{fixture, game};
use fnv_game::game::{menus, Game};
use fnv_game::{ui_functions, ui_more};
use fnv_script::vm::XVal;
use fnv_ui::{MemSource, Value};

fn path(value: &str) -> XVal {
    XVal::Str(value.into())
}

fn number(value: XVal) -> f64 {
    match value {
        XVal::Num(value) => value,
        other => panic!("expected a number, got {other:?}"),
    }
}

fn call(game: &mut Game<'_>, command: &str, args: &[XVal]) -> f64 {
    number(ui_functions::call(game, command, args).unwrap().unwrap())
}

fn load(game: &mut Game<'_>, name: &str) {
    let xml = format!(r#"<menu name="{name}">
        <class>&{name};</class>
        <_source>7</_source>
        <rect name="Pane"><image name="BC_CategoryAid">
            <width><copy src="io" trait="_BC_CategoryIconSize" /></width>
            <height><copy src="io" trait="_BC_CategoryIconSize" /></height>
            <_authored><copy src="io" trait="_source" /></_authored>
        </image></rect>
        <rect name="Duplicate"/><rect name="Duplicate"/>
    </menu>"#);
    let source = MemSource::default().with("menus/test.xml", &xml);
    game.ui_tree.load_menu(&source, "menus/test.xml").unwrap();
}

#[test]
fn numeric_setters_initialize_menu_traits_and_refresh_icon_dimensions() {
    let fixture = fixture();
    let mut game = game(&fixture);
    for (setter, getter) in [("SetUIFloatAlt", "GetUIFloatAlt"), ("SetUIFloat", "GetUIFloat")] {
        for (menu, code) in [("ContainerMenu", menus::CONTAINER), ("BarterMenu", menus::BARTER)] {
            load(&mut game, menu);
            game.open_menu(code);
            let size = format!("{menu}/_BC_CategoryIconSize");
            let active = format!("{menu}/_ActiveCategoryID");
            let icon = format!("{menu}/Pane/BC_CategoryAid");

            assert_eq!(call(&mut game, getter, &[path(&size)]), -999.0);
            for dimension in ["width", "height"] {
                assert_eq!(call(&mut game, getter, &[path(&format!("{icon}/{dimension}"))]), 0.0);
            }
            for (trait_path, value) in [(&size, 30.0), (&active, 100.0)] {
                assert_eq!(call(&mut game, setter, &[path(trait_path), XVal::Num(value)]), 1.0);
                assert_eq!(call(&mut game, getter, &[path(trait_path)]), value);
            }
            for dimension in ["width", "height"] {
                assert_eq!(call(&mut game, getter, &[path(&format!("{icon}/{dimension}"))]), 30.0);
            }
            assert_eq!(call(&mut game, setter, &[path(&size), XVal::Num(45.0)]), 1.0);
            assert_eq!(call(&mut game, getter, &[path(&format!("{icon}/width"))]), 45.0);

            let authored = format!("{icon}/_authored");
            assert_eq!(call(&mut game, getter, &[path(&authored)]), 7.0);
            assert_eq!(call(&mut game, setter, &[path(&authored), XVal::Num(20.0)]), 1.0);
            assert_eq!(call(&mut game, setter, &[path(&format!("{menu}/_source")), XVal::Num(10.0)]), 1.0);
            assert_eq!(call(&mut game, getter, &[path(&authored)]), 20.0);
        }
    }
}

#[test]
fn numeric_setters_reject_invalid_targets_and_only_numeric_single_setters_create() {
    let fixture = fixture();
    let mut game = game(&fixture);
    load(&mut game, "ContainerMenu");
    game.open_menu(menus::CONTAINER);
    for setter in ["SetUIFloat", "SetUIFloatAlt"] {
        for target in [
            "BarterMenu/_name",
            "ContainerMenu/Missing/_name",
            "ContainerMenu/bogus",
            "ContainerMenu/_",
            "ContainerMenu/Duplicate/_name",
            "ContainerMenu/*/_name",
            "ContainerMenu/Duplicate:3/_name",
            "ContainerMenu/Duplicate:no/_name",
        ] {
            assert_eq!(call(&mut game, setter, &[path(target), XVal::Num(1.0)]), 0.0, "{setter} {target}");
        }
    }
    let image = "ContainerMenu/Pane/BC_CategoryAid";
    let missing = format!("{image}/_name");
    for setter in ["SetUIString", "SetUIStringEx", "SetUIStringAlt"] {
        for target in [
            "BarterMenu/_name",
            "ContainerMenu/Missing/_name",
            "ContainerMenu/bogus",
            "ContainerMenu/_",
            "ContainerMenu/Duplicate/_name",
            "ContainerMenu/*/_name",
            "ContainerMenu/Duplicate:3/_name",
            "ContainerMenu/Duplicate:no/_name",
            &format!("{image}/string"),
            &format!("{image}/alpha"),
        ] {
            assert_eq!(call(&mut game, setter, &[path(target), path("text")]), 0.0, "{setter} {target}");
        }
    }
    let result = ui_more::call(
        &mut game, "SetUIFloatMultiple", None, &[path("ContainerMenu"), path("_name"), XVal::Num(1.0)],
    ).unwrap().unwrap();
    assert_eq!(number(result), 0.0);
    assert_eq!(call(&mut game, "GetUIFloatAlt", &[path(&missing)]), -999.0);
    assert_eq!(call(&mut game, "GetUIFloatAlt", &[path("ContainerMenu/_name")]), -999.0);
}

#[test]
fn numeric_setters_do_not_create_traits_during_menu_close() {
    let fixture = fixture();
    let mut game = game(&fixture);
    load(&mut game, "ContainerMenu");
    load(&mut game, "HUDMainMenu");
    game.open_menu(menus::CONTAINER);
    assert_eq!(call(&mut game, "SetUIFloat", &[path("ContainerMenu/_openLegacy"), XVal::Num(1.0)]), 1.0);
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("ContainerMenu/_openAlt"), XVal::Num(1.0)]), 1.0);
    game.run_query(r#"Begin Function {}
SetOnMenuCloseEventHandler (begin function {int code}
SetUIFloat "HUDMainMenu/_legacyResult" (SetUIFloat "ContainerMenu/_closedLegacy" 1)
SetUIFloatAlt "HUDMainMenu/_altResult" (SetUIFloatAlt "ContainerMenu/_closedAlt" 1)
SetUIFloat "HUDMainMenu/_existingLegacy" (SetUIFloat "ContainerMenu/_openLegacy" 7)
SetUIFloatAlt "HUDMainMenu/_existingAlt" (SetUIFloatAlt "ContainerMenu/_openAlt" 9)
end) 1 1008
End
"#, Default::default()).unwrap();

    assert_eq!(game.close_menu(), Some(menus::CONTAINER));
    assert!(game.ui_tree.menu("ContainerMenu").is_some());
    for trait_name in ["_legacyResult", "_altResult"] {
        assert_eq!(game.ui_tree.get_float(&format!("HUDMainMenu/{trait_name}")), Some(0.0));
    }
    for trait_name in ["_closedLegacy", "_closedAlt"] {
        assert_eq!(game.ui_tree.get_float(&format!("ContainerMenu/{trait_name}")), None);
    }
    for (trait_name, written, value) in [("_existingLegacy", "_openLegacy", 7.0), ("_existingAlt", "_openAlt", 9.0)] {
        assert_eq!(game.ui_tree.get_float(&format!("HUDMainMenu/{trait_name}")), Some(1.0));
        assert_eq!(game.ui_tree.get_float(&format!("ContainerMenu/{written}")), Some(value));
    }
    assert_eq!(call(&mut game, "SetUIFloat", &[path("ContainerMenu/_afterLegacy"), XVal::Num(1.0)]), 0.0);
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("ContainerMenu/_afterAlt"), XVal::Num(1.0)]), 0.0);
    assert_eq!(game.ui_tree.get_float("ContainerMenu/_afterLegacy"), None);
    assert_eq!(game.ui_tree.get_float("ContainerMenu/_afterAlt"), None);
}

#[test]
fn compiled_numeric_setters_create_only_on_one_complete_wildcard_match() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default()
        .with("one.xml", r#"<menu name="One"><rect name="Row"/></menu>"#)
        .with("two.xml", r#"<menu name="Two"><rect name="Row"><image name="Icon"/></rect><rect name="Row"/></menu>"#)
        .with("nested.xml", r#"<menu name="Nested"><rect name="Row"><image name="Icon"/></rect><rect name="Row"><image name="Icon"/></rect></menu>"#);
    for file in ["one.xml", "two.xml", "nested.xml"] {
        game.ui_tree.load_menu(&source, file).unwrap();
    }
    for (setter, name) in [("SetUIFloat", "_legacy"), ("SetUIFloatAlt", "_alt")] {
        for (tile_path, expected) in [
            ("One/*", 1.0),
            ("Two/*", 0.0),
            ("Two/*/*", 1.0),
            ("Nested/*/*", 0.0),
        ] {
            let script = format!("Begin Function {{}}\nSetFunctionValue ({setter} \"{tile_path}/{name}\" 5)\nEnd\n");
            assert_eq!(number(game.run_query(&script, Default::default()).unwrap()), expected, "{setter} {tile_path}");
        }
        for tile in ["One/Row", "Two/Row/Icon"] {
            assert_eq!(game.ui_tree.get_float(&format!("{tile}/{name}")), Some(5.0));
        }
        for tile in ["Two/Row:0", "Two/Row:1", "Nested/Row:0/Icon", "Nested/Row:1/Icon"] {
            assert_eq!(game.ui_tree.get_float(&format!("{tile}/{name}")), None);
        }
    }
}

#[test]
fn compiled_numeric_setters_match_literal_colons_in_tile_names() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default().with(
        "menu.xml",
        r#"<menu name="Menu"><rect name="Pane"><rect name="Row:Label"/>
            <rect name="Duplicate:Label"/><rect name="Duplicate:Label"/></rect><rect name="Empty"/></menu>"#,
    );
    for setter in ["SetUIFloat", "SetUIFloatAlt"] {
        game.ui_tree.load_menu(&source, "menu.xml").unwrap();
        for (target, expected) in [
            ("Menu/*/Row:Absent/_name", 0.0),
            ("Menu/*/Duplicate:Label/_name", 0.0),
            ("Menu/*/Row:Label/_name", 1.0),
        ] {
            let script = format!("Begin Function {{}}\nSetFunctionValue ({setter} \"{target}\" 5)\nEnd\n");
            assert_eq!(number(game.run_query(&script, Default::default()).unwrap()), expected, "{setter} {target}");
            assert_eq!(
                game.ui_tree.get_float("Menu/Pane/Row:Label/_name"),
                (expected == 1.0).then_some(5.0),
            );
        }
        for tile in ["Menu", "Menu/Empty", "Menu/Pane", "Menu/Pane/Duplicate:Label:0", "Menu/Pane/Duplicate:Label:1"] {
            assert_eq!(game.ui_tree.get_float(&format!("{tile}/_name")), None, "{setter} {tile}");
        }
    }
}

#[test]
fn compiled_numeric_setters_preserve_existing_pseudo_tile_traits_without_creating_new_ones() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default().with("custom.xml", r#"<menu name="Custom"/>"#);
    for (root, tile) in [
        ("screen()", game.ui_tree.screen()),
        ("strings()", game.ui_tree.strings()),
        ("globals()", game.ui_tree.globals()),
    ] {
        game.ui_tree.set_trait(tile, "_authored", Value::Num(1.0));
        for (setter, value) in [("SetUIFloat", 2.0), ("SetUIFloatAlt", 3.0)] {
            for (name, result, expected) in [("_name", 0.0, None), ("_authored", 1.0, Some(value))] {
                let target = format!("{root}/{name}");
                let script = format!("Begin Function {{}}\nSetFunctionValue ({setter} \"{target}\" {value})\nEnd\n");
                assert_eq!(number(game.run_query(&script, Default::default()).unwrap()), result, "{setter} {target}");
                assert_eq!(game.ui_tree.get_float(&target), expected, "{setter} {target}");
            }
        }
    }
    for setter in ["SetUIFloat", "SetUIFloatAlt"] {
        game.ui_tree.load_menu(&source, "custom.xml").unwrap();
        assert_eq!(call(&mut game, setter, &[path("Custom/_name"), XVal::Num(5.0)]), 1.0);
        assert_eq!(game.ui_tree.get_float("Custom/_name"), Some(5.0));
    }
}

#[test]
fn numeric_setters_materialize_omitted_builtin_depth_and_alpha_traits() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default().with("inv.xml", r#"
        <menu name="InventoryMenu">
            <class>&InventoryMenu;</class>
            <rect name="GLOW_BRANCH">
                <rect name="IM_MainRect">
                    <rect name="IconWrap">
                        <image name="IM_ItemIcon"><width>380</width><height>380</height></image>
                    </rect>
                </rect>
            </rect>
        </menu>
    "#);
    game.ui_tree.load_menu(&source, "inv.xml").unwrap();
    game.open_menu(menus::INVENTORY);

    let depth_path = r"InventoryMenu\GLOW_BRANCH\IM_MainRect\IconWrap\IM_ItemIcon\depth";
    let alpha_path = r"InventoryMenu\GLOW_BRANCH\IM_MainRect\IconWrap\IM_ItemIcon\alpha";
    let bogus_path = r"InventoryMenu\GLOW_BRANCH\IM_MainRect\IconWrap\IM_ItemIcon\bogus";

    assert_eq!(call(&mut game, "GetUIFloat", &[path(depth_path)]), -999.0);
    assert_eq!(call(&mut game, "GetUIFloat", &[path(alpha_path)]), -999.0);

    assert_eq!(call(&mut game, "SetUIFloat", &[path(depth_path), XVal::Num(7.0)]), 1.0);
    assert_eq!(call(&mut game, "SetUIFloat", &[path(alpha_path), XVal::Num(75.0)]), 1.0);
    assert_eq!(call(&mut game, "SetUIFloat", &[path(bogus_path), XVal::Num(1.0)]), 0.0);

    assert_eq!(call(&mut game, "GetUIFloat", &[path(depth_path)]), 7.0);
    assert_eq!(call(&mut game, "GetUIFloat", &[path(alpha_path)]), 75.0);
    assert_eq!(call(&mut game, "GetUIFloat", &[path(bogus_path)]), -999.0);

    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path(alpha_path), XVal::Num(255.0)]), 1.0);
    assert_eq!(call(&mut game, "GetUIFloatAlt", &[path(alpha_path)]), 255.0);
}

#[test]
fn omitted_visibility_respects_uniqueness_and_close_callbacks() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default().with("visibility.xml", r#"
        <menu name="ContainerMenu">
            <class>&ContainerMenu;</class>
            <rect name="Row"/><rect name="Row"/>
            <rect name="Authored"><visible>7</visible></rect>
        </menu>
    "#);
    load(&mut game, "HUDMainMenu");
    game.ui_tree.load_menu(&source, "visibility.xml").unwrap();
    game.open_menu(menus::CONTAINER);

    let getters = ["GetUIFloat", "GetUIFloatAlt"];
    let setters = [("SetUIFloat", XVal::Num(0.0)), ("SetUIFloatAlt", XVal::Num(0.0)),
                   ("SetUIString", path("&false")), ("SetUIStringAlt", path("&false"))];
    let target = "ContainerMenu/Row/visible";
    for getter in getters {
        assert_eq!(call(&mut game, getter, &[path(target)]), -999.0);
    }
    for (setter, value) in &setters {
        assert_eq!(call(&mut game, setter, &[path(target), value.clone()]), 0.0);
    }
    for target in ["ContainerMenu/Row:0/visible", "ContainerMenu/Row:1/visible"] {
        assert_eq!(game.ui_tree.get_float(target), None);
        for getter in getters {
            assert_eq!(call(&mut game, getter, &[path(target)]), 1.0);
        }
    }

    game.run_query(r#"Begin Function {}
SetOnMenuCloseEventHandler (begin function {int code}
SetUIFloat "HUDMainMenu/_closedRead" (GetUIFloat "ContainerMenu/Row:0/visible")
SetUIFloat "HUDMainMenu/_closedReadAlt" (GetUIFloatAlt "ContainerMenu/Row:1/visible")
SetUIFloat "HUDMainMenu/_closedWrite" (SetUIFloat "ContainerMenu/Row:0/visible" 1)
SetUIFloat "HUDMainMenu/_closedWriteAlt" (SetUIFloatAlt "ContainerMenu/Row:1/visible" 1)
SetUIString "ContainerMenu/Row:0/visible" "&false"
SetUIFloat "HUDMainMenu/_closedTextRead" (GetUIFloat "ContainerMenu/Row:0/visible")
SetUIFloat "HUDMainMenu/_closedTextAlt" (SetUIStringAlt "ContainerMenu/Row:1/visible" "&false")
SetUIFloat "HUDMainMenu/_authoredRead" (GetUIFloatAlt "ContainerMenu/Authored/visible")
SetUIFloat "HUDMainMenu/_authoredWrite" (SetUIStringAlt "ContainerMenu/Authored/visible" "&false")
end) 1 1008
End
"#, Default::default()).unwrap();

    assert_eq!(game.close_menu(), Some(menus::CONTAINER));
    assert!(game.ui_tree.menu("ContainerMenu").is_some());
    for name in ["_closedRead", "_closedReadAlt", "_closedTextRead"] {
        assert_eq!(game.ui_tree.get_float(&format!("HUDMainMenu/{name}")), Some(-999.0));
    }
    for name in ["_closedWrite", "_closedWriteAlt", "_closedTextAlt"] {
        assert_eq!(game.ui_tree.get_float(&format!("HUDMainMenu/{name}")), Some(0.0));
    }
    for target in ["ContainerMenu/Row:0/visible", "ContainerMenu/Row:1/visible"] {
        assert_eq!(game.ui_tree.get_float(target), None);
        for getter in getters {
            assert_eq!(call(&mut game, getter, &[path(target)]), -999.0);
        }
        for (setter, value) in &setters {
            assert_eq!(call(&mut game, setter, &[path(target), value.clone()]), 0.0);
        }
        assert_eq!(game.ui_tree.get_float(target), None);
    }
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/_authoredRead"), Some(7.0));
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/_authoredWrite"), Some(1.0));
    assert_eq!(game.ui_tree.get_string("ContainerMenu/Authored/visible").as_deref(), Some("&false"));
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("ContainerMenu/Authored/visible"), XVal::Num(9.0)]), 1.0);
    assert_eq!(call(&mut game, "GetUIFloatAlt", &[path("ContainerMenu/Authored/visible")]), 9.0);

    let source = MemSource::default().with("rows.xml", r#"<menu name="Rows"><rect name="Row"/><rect name="Row"/></menu>"#);
    game.ui_tree.load_menu(&source, "rows.xml").unwrap();
    for target in ["Rows/Row/visible", "Rows/*/visible"] {
        for getter in getters {
            assert_eq!(call(&mut game, getter, &[path(target)]), -999.0);
        }
        for (setter, value) in &setters {
            assert_eq!(call(&mut game, setter, &[path(target), value.clone()]), 0.0);
        }
    }
    assert_eq!(game.ui_tree.get_float("Rows/Row:0/visible"), None);
    assert_eq!(game.ui_tree.get_float("Rows/Row:1/visible"), None);
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("Rows/Row:0/visible"), XVal::Num(0.0)]), 1.0);
    assert_eq!(call(&mut game, "SetUIString", &[path("Rows/Row:1/visible"), path("&false")]), 1.0);
    assert_eq!(game.ui_tree.get_float("Rows/Row:0/visible"), Some(0.0));
    assert_eq!(game.ui_tree.get_string("Rows/Row:1/visible").as_deref(), Some("&false"));
}

#[test]
fn omitted_visibility_requires_the_resident_pipboy_tab_to_be_open() {
    let fixture = fixture();
    for (menu, code) in [("InventoryMenu", menus::INVENTORY), ("MapMenu", menus::MAP), ("StatsMenu", menus::STATS)] {
        let mut game = game(&fixture);
        load(&mut game, "HUDMainMenu");
        assert_eq!(call(&mut game, "GetUIFloatAlt", &[path("HUDMainMenu/Duplicate:0/visible")]), 1.0);

        let source = MemSource::default().with("pipboy.xml", &format!(r#"
            <menu name="{menu}">
                <class>&{menu};</class>
                <rect name="Omitted"/><rect name="Writable"/>
                <rect name="Authored"><visible>7</visible></rect>
            </menu>
        "#));
        game.ui_tree.load_menu(&source, "pipboy.xml").unwrap();
        let omitted = format!("{menu}/Omitted/visible");
        let writable = format!("{menu}/Writable/visible");
        let authored = format!("{menu}/Authored/visible");

        game.open_menu(code);
        assert_eq!(call(&mut game, "GetUIFloatAlt", &[path(&omitted)]), 1.0, "{menu}");
        assert_eq!(call(&mut game, "SetUIFloatAlt", &[path(&writable), XVal::Num(0.0)]), 1.0, "{menu}");
        assert_eq!(game.ui_tree.get_float(&writable), Some(0.0));

        let script = format!(r#"Begin Function {{}}
SetOnMenuCloseEventHandler (begin function {{int code}}
SetUIFloat "HUDMainMenu/_closedRead" (GetUIFloatAlt "{omitted}")
SetUIFloat "HUDMainMenu/_closedWrite" (SetUIFloat "{omitted}" 1)
SetUIFloat "HUDMainMenu/_closedTextWrite" (SetUIStringAlt "{omitted}" "&false")
SetUIFloat "HUDMainMenu/_authoredRead" (GetUIFloat "{authored}")
SetUIFloat "HUDMainMenu/_authoredWrite" (SetUIFloatAlt "{authored}" 9)
end) 1 {code}
End
"#);
        game.run_query(&script, Default::default()).unwrap();

        assert_eq!(game.close_menu(), Some(code));
        assert!(!game.menu_open(code));
        assert!(game.ui_tree.menu(menu).is_some());
        for (name, expected) in [
            ("_closedRead", -999.0), ("_closedWrite", 0.0), ("_closedTextWrite", 0.0),
            ("_authoredRead", 7.0), ("_authoredWrite", 1.0),
        ] {
            assert_eq!(game.ui_tree.get_float(&format!("HUDMainMenu/{name}")), Some(expected), "{menu}");
        }
        assert_eq!(game.ui_tree.get_float(&omitted), None);
        assert_eq!(call(&mut game, "GetUIFloat", &[path(&omitted)]), 1.0, "{menu} closed child visible reads 1.0 outside OnMenuClose");
        assert_eq!(call(&mut game, "GetUIFloat", &[path(&format!("{menu}/visible"))]), -999.0, "{menu} closed root stays gated");
        assert_eq!(call(&mut game, "GetUIFloatAlt", &[path(&authored)]), 9.0);
    }
}

#[test]
fn startup_numeric_setter_materializes_child_visible_on_closed_resident_menu() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default().with("stats.xml", r#"
        <menu name="StatsMenu">
            <class>&StatsMenu;</class>
            <rect name="Card">
                <text name="ValueText"><string>130/655</string></text>
                <text name="MirrorText">
                    <visible><copy src="sibling(ValueText)" trait="visible"/></visible>
                    <string><copy src="sibling(ValueText)" trait="string"/></string>
                </text>
                <text name="HiddenText"><string>sample</string></text>
            </rect>
        </menu>
    "#);
    game.ui_tree.load_menu(&source, "stats.xml").unwrap();
    game.ui_tree.update();
    // Before startup script runs, omitted `visible` traits are absent in the raw tree,
    // yet `GetUIFloat` / `GetUIFloatAlt` read `1.0` on closed resident menu children.
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/ValueText/visible"), None);
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/HiddenText/visible"), None);
    assert_eq!(call(&mut game, "GetUIFloat", &[path("StatsMenu/Card/ValueText/visible")]), 1.0);
    assert_eq!(call(&mut game, "GetUIFloatAlt", &[path("StatsMenu/Card/HiddenText/visible")]), 1.0);
    // Closed non-resident menu root and children remain unreadable/unwritable (`-999.0`).
    let msg_source = MemSource::default().with("msg.xml", r#"
        <menu name="MessageMenu">
            <class>&MessageMenu;</class>
            <rect name="MM_MainRect"><text name="MM_Title"><string>hi</string></text></rect>
        </menu>
    "#);
    game.ui_tree.load_menu(&msg_source, "msg.xml").unwrap();
    assert_eq!(call(&mut game, "GetUIFloat", &[path("MessageMenu/visible")]), -999.0);
    assert_eq!(call(&mut game, "GetUIFloat", &[path("MessageMenu/MM_MainRect/visible")]), -999.0);
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("MessageMenu/MM_MainRect/visible"), XVal::Num(0.0)]), 0.0);
    // Menu root omitted visibility remains unreadable/unwritable while closed.
    assert_eq!(call(&mut game, "GetUIFloatAlt", &[path("StatsMenu/visible")]), -999.0);
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("StatsMenu/visible"), XVal::Num(0.0)]), 0.0);
    assert_eq!(game.ui_tree.get_float("StatsMenu/visible"), None);
    // Non-numeric setters on omitted child `visible` remain rejected while the resident menu is closed.
    assert_eq!(call(&mut game, "SetUIStringAlt", &[path("StatsMenu/Card/HiddenText/visible"), path("&false")]), 0.0);
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/HiddenText/visible"), None);
    // Non-root child omitted visibility can be materialized by startup numeric `SetUIFloat` / `SetUIFloatAlt`.
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("StatsMenu/Card/HiddenText/visible"), XVal::Num(0.0)]), 1.0);
    assert_eq!(call(&mut game, "SetUIFloat", &[path("StatsMenu/Card/ValueText/visible"), XVal::Num(1.0)]), 1.0);
    game.ui_tree.update();
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/HiddenText/visible"), Some(0.0));
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/ValueText/visible"), Some(1.0));
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/MirrorText/visible"), Some(1.0));
    // Subsequent updates to the materialized child trait propagate to sibling expressions.
    assert_eq!(call(&mut game, "SetUIFloatAlt", &[path("StatsMenu/Card/ValueText/visible"), XVal::Num(0.0)]), 1.0);
    game.ui_tree.update();
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/ValueText/visible"), Some(0.0));
    assert_eq!(game.ui_tree.get_float("StatsMenu/Card/MirrorText/visible"), Some(0.0));
}

#[test]
fn string_setters_materialize_user_traits_and_refresh_template_text_copies() {
    let fixture = fixture();
    let mut game = game(&fixture);
    let source = MemSource::default().with("hud.xml", r#"
        <menu name="HUDMainMenu">
            <class>&HUDMainMenu;</class>
            <rect name="NotifHost">
                <text name="s"><string><copy src="parent()" trait="_s"/></string></text>
                <text name="i"><string><copy src="parent()" trait="_i"/></string></text>
            </rect>
            <template name="NotifTemplate">
                <rect name="NotifRect">
                    <_i>Interface\Icons\Message Icons\default.dds</_i>
                    <text name="txt"><string> <copy src="parent()" trait="_s"/> </string></text>
                    <text name="shd"><string> <copy src="parent()" trait="_s"/> </string></text>
                    <image name="ico"><filename> <copy src="parent()" trait="_i"/> </filename></image>
                </rect>
            </template>
        </menu>
    "#);
    game.ui_tree.load_menu(&source, "hud.xml").unwrap();
    game.ui_tree.update();

    let get_str = |game: &mut Game<'_>, p: &str| -> String {
        match ui_functions::call(game, "GetUIString", &[path(p)]).unwrap().unwrap() {
            XVal::Str(s) => s,
            other => panic!("expected string for {p}, got {other:?}"),
        }
    };

    // Before SetUIString materializes `_s` and `_i`, neither exists on NotifHost.
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\_s"), "");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\_i"), "");

    // Materialize `_s` and `_i` on NotifHost via SetUIString and verify `<copy src="parent()" .../>` updates.
    assert_eq!(call(&mut game, "SetUIString", &[path(r"HudMainMenu\NotifHost\_s"), path("10mm Round (10) added")]), 1.0);
    assert_eq!(call(&mut game, "SetUIString", &[path(r"HudMainMenu\NotifHost\_i"), path(r"Interface\Icons\ammo.dds")]), 1.0);
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\_s"), "10mm Round (10) added");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\s\string"), "10mm Round (10) added");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\i\string"), r"Interface\Icons\ammo.dds");

    // Instantiate template clone with trailing backslash, then materialize `_s` on the
    // clone and verify both `txt/string` and `shd/string` render text, not "0".
    assert_eq!(call(&mut game, "AddTileFromTemplate", &[path(r"HudMainMenu\NotifHost\|NotifTemplate|1")]), 1.0);
    game.ui_tree.update();
    let msg = get_str(&mut game, r"HudMainMenu\NotifHost\_s");
    let icon = get_str(&mut game, r"HudMainMenu\NotifHost\_i");
    assert_eq!(call(&mut game, "SetUIString", &[path(r"HudMainMenu\NotifHost\1\_s"), path(&msg)]), 1.0);
    assert_eq!(call(&mut game, "SetUIString", &[path(r"HudMainMenu\NotifHost\1\_i"), path(&icon)]), 1.0);
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\1\_s"), "10mm Round (10) added");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\1\txt\string"), "10mm Round (10) added");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\1\shd\string"), "10mm Round (10) added");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\1\ico\filename"), r"Interface\Icons\ammo.dds");

    // SetUIStringEx and SetUIStringAlt also materialize missing underscore-prefixed user traits.
    assert_eq!(call(&mut game, "SetUIStringEx", &[path(r"HudMainMenu\NotifHost\_ex"), path("ex-value")]), 1.0);
    assert_eq!(call(&mut game, "SetUIStringAlt", &[path(r"HudMainMenu\NotifHost\_alt"), path("alt-value")]), 1.0);
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\_ex"), "ex-value");
    assert_eq!(get_str(&mut game, r"HudMainMenu\NotifHost\_alt"), "alt-value");

    // Closed-menu lifetime guard still blocks creating new user string traits during close.
    load(&mut game, "ContainerMenu");
    game.open_menu(menus::CONTAINER);
    assert_eq!(call(&mut game, "SetUIStringAlt", &[path("ContainerMenu/_openStr"), path("before")]), 1.0);
    game.run_query(r#"Begin Function {}
SetOnMenuCloseEventHandler (begin function {int code}
SetUIFloat "HUDMainMenu/_closedStrNew" (SetUIString "ContainerMenu/_closedStr" "nope")
SetUIFloat "HUDMainMenu/_closedStrAltNew" (SetUIStringAlt "ContainerMenu/_closedStrAlt" "nope")
SetUIFloat "HUDMainMenu/_closedStrExisting" (SetUIString "ContainerMenu/_openStr" "after")
end) 1 1008
End
"#, Default::default()).unwrap();
    assert_eq!(game.close_menu(), Some(menus::CONTAINER));
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/_closedStrNew"), Some(0.0));
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/_closedStrAltNew"), Some(0.0));
    assert_eq!(game.ui_tree.get_float("HUDMainMenu/_closedStrExisting"), Some(1.0));
    assert_eq!(get_str(&mut game, "ContainerMenu/_closedStr"), "");
    assert_eq!(get_str(&mut game, "ContainerMenu/_closedStrAlt"), "");
    assert_eq!(get_str(&mut game, "ContainerMenu/_openStr"), "after");
}
