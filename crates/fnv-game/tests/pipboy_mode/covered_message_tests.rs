use super::*;

fn run(g: &mut Game<'_>, body: &str) {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap();
}

#[test]
fn message_close_callback_opens_one_tutorial_over_the_pipboy() {
    for queue_second_box in [false, true] {
        let f = fixture();
        let mut g = game(&f);
        run(&mut g, "SetOnMenuCloseEventHandler (begin function {int i}\nShowTutorialMenu OwnTutorialMsg\nend) 1 1001");
        g.open_menu(menus::STATS);
        g.show_box_buttons(FormId(0x820), 2);
        if queue_second_box {
            g.show_box_buttons(FormId(0x821), 2);
        }

        assert_eq!(g.close_menu(), Some(menus::MESSAGE));
        if queue_second_box {
            assert_eq!(g.pipboy_under_message(), Some(menus::STATS));
            assert_eq!(g.boxes, [FormId(0x821)]);
            assert_eq!(g.close_menu(), Some(menus::MESSAGE));
        }

        assert_eq!(g.menu, Some(menus::TUTORIAL));
        assert_eq!(g.menu_under, Some(menus::STATS));
        assert_eq!(g.tutorial, [TUT_MSG]);
        assert_eq!(g.close_menu(), Some(menus::TUTORIAL));
        assert_eq!(g.menu, Some(menus::STATS));
        assert!(g.menu_under.is_none());
        assert!(g.tutorial.is_empty());
    }
}

#[test]
fn toggle_pipboy_closes_only_the_covered_page() {
    let f = fixture();
    let mut g = game(&f);
    let message = FormId(0x820);
    run(&mut g, "TogglePipBoy 1003");
    g.message_box = Some(fnv_game::game::MessageBox {
        message, buttons: 2, pressed: None, owner: None, hidden: Vec::new(),
    });
    g.show_box_buttons(message, 2);
    run(&mut g, "TogglePipBoy");

    assert_eq!(g.menu, Some(menus::MESSAGE));
    assert!(!g.menu_open(menus::PIPBOY));
    assert_eq!(g.boxes, [message]);
    assert_eq!(g.message_box.as_ref().unwrap().pressed, None);
    g.press_button(1).unwrap();
    assert_eq!(g.message_box.as_ref().unwrap().pressed, Some(1));
    assert_eq!(g.menu, None);

    run(&mut g, "TogglePipBoy 1023");
    g.show_tutorial(TUT_MSG);
    run(&mut g, "TogglePipBoy");
    assert_eq!(g.menu, Some(menus::TUTORIAL));
    assert!(!g.menu_open(menus::PIPBOY));
}
