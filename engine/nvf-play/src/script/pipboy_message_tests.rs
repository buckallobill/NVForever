use super::*;

mod answer_input_tests;

#[test]
fn modal_message_answers_over_each_pipboy_page() {
    for code in [menus::INVENTORY, menus::STATS, menus::MAP] {
        let mut state = ScriptState::over_no_plugins();
        let rt = state.rt.as_mut().unwrap();
        rt.game.open_menu(code);
        let message = FormId(0x100);
        rt.game.message_box = Some(fnv_game::game::MessageBox {
            message,
            buttons: 2,
            pressed: None,
            owner: None,
            hidden: Vec::new(),
        });
        rt.game.show_box_buttons(message, 2);

        assert_eq!(rt.game.open_menu_code(), Some(MENU_MESSAGE));
        assert!(rt.game.menu_open(menus::PIPBOY));
        assert!(rt.game.menu_open(code));
        assert!(crate::pipboy::box_holds_keys(Some(&rt.game), None));
        assert!(rt.answer(Some(1)));
        rt.finish_answer();
        let query = "Begin Function {}\nSetFunctionValue (GetButtonPressed)\nEnd\n";
        assert_eq!(rt.game.run_query(query, Default::default()).unwrap(), fnv_script::vm::XVal::Num(1.0));
        assert_eq!(rt.game.run_query(query, Default::default()).unwrap(), fnv_script::vm::XVal::Num(-1.0));

        assert_eq!(rt.game.open_menu_code(), Some(code));
        assert!(!rt.game.menu_open(MENU_MESSAGE));
        assert!(!crate::pipboy::box_holds_keys(Some(&rt.game), None));
        assert!(rt.game.boxes.is_empty());
        let opens = rt.game.events.iter().filter(|e| matches!(e.kind, fnv_game::trace::EventKind::MenuOpened { menu } if menu == code)).count();
        assert_eq!(opens, 1, "uncovering an open page does not reopen it");
    }
}

#[test]
fn message_queue_keeps_page_covered_until_the_last_answer() {
    let mut state = ScriptState::over_no_plugins();
    let rt = state.rt.as_mut().unwrap();
    rt.game.open_menu(menus::MAP);
    rt.game.show_box_buttons(FormId(0x100), 2);
    rt.game.show_box_buttons(FormId(0x101), 2);
    assert!(rt.answer(Some(0)));
    rt.finish_answer();
    assert_eq!(rt.game.boxes, [FormId(0x101)]);
    assert_eq!(rt.game.pipboy_under_message(), Some(menus::MAP));
    assert_eq!(rt.game.close_all_menus(), [MENU_MESSAGE, menus::MAP]);
    assert!(!rt.game.in_menu());
}

#[test]
fn a_message_still_waits_behind_other_menus() {
    let mut state = ScriptState::over_no_plugins();
    let rt = state.rt.as_mut().unwrap();
    rt.game.open_menu(menus::START);
    rt.game.show_box_buttons(FormId(0x100), 2);
    assert_eq!(rt.game.open_menu_code(), Some(menus::START));
    rt.game.close_menu();
    assert_eq!(rt.game.open_menu_code(), Some(MENU_MESSAGE));
}
