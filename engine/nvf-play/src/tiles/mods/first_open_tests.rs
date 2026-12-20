use super::*;
use fnv_script::vm::XVal;

fn read_trigger(game: &mut fnv_game::Game<'_>) -> f64 {
    use fnv_game::ui_functions::call;
    // MCM checks the pause column through GetUIFloat before its stage reads the
    // trigger through GetMCMFloat. The first read evaluates pending tile expressions.
    let path = XVal::Str(format!("{COLUMN}/childcount"));
    assert_eq!(call(game, "GetUIFloat", &[path]).unwrap().unwrap(), XVal::Num(8.0));
    let args = [XVal::Num(4.0), XVal::Num(0.0), XVal::Str("_clicked".into())];
    call(game, "GetMCMFloat", &args).unwrap().unwrap().num().unwrap()
}

#[test]
fn trigger_survives_script_ui_reads_and_respects_unclick_mask() {
    let mut state = crate::script::ScriptState::over_no_plugins();
    let game = &mut state.rt.as_mut().unwrap().game;
    let src = fnv_ui::MemSource::default().with(
        r"menus\options\start_menu.xml",
        r#"<menu name="StartMenu">
            <class>&StartMenu;</class>
            <rect name="NOGLOW_BRANCH"><rect name="main_container"/></rect>
            <rect name="MCM">
                <_Menu>0</_Menu>
                <_UnClick>1</_UnClick>
                <rect name="Options"/>
                <rect name="Scale"/>
                <rect name="List"/>
                <hotrect name="MCM_Trigger">
                    <_clicked>
                        <sub src="parent()" trait="_UnClick"/>
                        <add src="me()" trait="clicked"/>
                        <max>0</max>
                        <min>1</min>
                    </_clicked>
                </hotrect>
            </rect>
        </menu>"#,
    );
    game.ui_tree.load_menu(&src, r"menus\options\start_menu.xml").unwrap();
    game.ui_tree.update();

    let mut page = ModsPage { frames: CLICK_AT + WAIT_FOR, ..Default::default() };
    tick(game, &mut page);
    assert!(page.clicking);
    assert_eq!(read_trigger(game), 0.0);

    assert!(game.ui_tree.set_float(&format!("{MCM}/_UnClick"), 0.0));
    tick(game, &mut page);
    assert_eq!(read_trigger(game), 1.0);

    assert!(game.ui_tree.set_float(&format!("{MCM}/_Menu"), 1.0));
    tick(game, &mut page);
    assert!(page.mcm_open);
    assert!(!page.clicking);
    assert_eq!(read_trigger(game), 0.0);
}
