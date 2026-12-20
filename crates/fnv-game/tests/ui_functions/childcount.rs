//! Script `GetUIFloat` / `GetUIFloatAlt` reads of structural `childcount` on
//! open/HUD menu tiles (preserving explicit `childcount` overrides, closed-menu absence,
//! missing-tile `NOT_FOUND`, and `Tile::get` / `Ui::get_float` absence semantics).

use super::*;

#[test]
fn get_ui_float_reports_structural_childcount_and_preserves_overrides_and_closed_menus() {
    let f = fixture();
    let mut g = game(&f);
    let src = MemSource::default()
        .with(
            r"menus\main\hud_main_menu.xml",
            r#"<menu name="HUDMainMenu">
              <rect name="WidgetPanel">
                <rect name="IconContainer"/>
                <rect name="ExplicitZero"><childcount>0</childcount><rect name="Only"/></rect>
                <rect name="ExplicitEight"><childcount>8</childcount><rect name="One"/></rect>
                <template name="IconTpl"><image name="Icon"/></template>
              </rect>
            </menu>"#,
        )
        .with(
            r"menus\options\start_menu.xml",
            r#"<menu name="StartMenu">
              <class>&StartMenu;</class>
              <rect name="NOGLOW_BRANCH"><rect name="main_container"><rect name="Row"/></rect></rect>
            </menu>"#,
        );
    g.ui_tree.load_menu(&src, r"menus\main\hud_main_menu.xml").unwrap();
    g.ui_tree.load_menu(&src, r"menus\options\start_menu.xml").unwrap();
    g.ui_tree.update();

    // HUDMainMenu is always available: direct child count updates across template add & unload.
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s(r"HUDMainMenu\WidgetPanel\IconContainer\childcount")])), 0.0);
    assert_eq!(n(run(&mut g, "GetUIFloat", &[s("HUDMainMenu/WidgetPanel/IconContainer/childcount")])), 0.0);
    assert_eq!(g.ui_tree.get_float("HUDMainMenu/WidgetPanel/IconContainer/childcount"), None, "Ui::get_float keeps absence semantics");

    assert_eq!(n(run(&mut g, "AddTileFromTemplate", &[s(r"HUDMainMenu\WidgetPanel\IconContainer|IconTpl|Icon")])), 1.0);
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s(r"HUDMainMenu\WidgetPanel\IconContainer\childcount")])), 1.0);

    assert_eq!(n(run(&mut g, "AddTileFromTemplate", &[s(r"HUDMainMenu\WidgetPanel\IconContainer|IconTpl|Icon")])), 1.0);
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s(r"HUDMainMenu\WidgetPanel\IconContainer\childcount")])), 2.0);

    assert_eq!(n(run(&mut g, "UnloadUIComponent", &[s(r"HUDMainMenu\WidgetPanel\IconContainer\Icon:0")])), 1.0);
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s(r"HUDMainMenu\WidgetPanel\IconContainer\childcount")])), 1.0);

    // Explicit childcount traits take precedence (including explicit zero).
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s("HUDMainMenu/WidgetPanel/ExplicitZero/childcount")])), 0.0);
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s("HUDMainMenu/WidgetPanel/ExplicitEight/childcount")])), 8.0);

    // Closed StartMenu keeps NOT_FOUND (-999) when no explicit childcount trait is present;
    // once StartMenu is open, structural childcount reads its live children.
    assert_eq!(n(run(&mut g, "GetUIFloat", &[s("StartMenu/NOGLOW_BRANCH/main_container/childcount")])), NOT_FOUND);
    g.open_menu(fnv_game::game::menus::START);
    assert_eq!(n(run(&mut g, "GetUIFloat", &[s("StartMenu/NOGLOW_BRANCH/main_container/childcount")])), 1.0);

    // Missing tile path still returns NOT_FOUND.
    assert_eq!(n(run(&mut g, "GetUIFloatAlt", &[s("HUDMainMenu/WidgetPanel/Missing/childcount")])), NOT_FOUND);
}
