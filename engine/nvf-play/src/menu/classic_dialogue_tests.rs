//! Classic dialogue through the real barter request/open systems, with authored data.
use super::*;
use fnv_esm::{raw::{write_subrecords, Subrecord}, Plugin};

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord { Subrecord { sig: *sig, data, extended: false } }
fn z(text: &str) -> Vec<u8> { [text.as_bytes(), &[0]].concat() }
fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}
fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> { group(*sig, 0, body) }

fn fixture() -> Vec<u8> {
    let inventory = |item: u32| sub(b"CNTO", [item.to_le_bytes(), 1i32.to_le_bytes()].concat());
    let actor = |sig, id| record(sig, id, &[inventory(0x901)]);
    let list = |sig, id, actor: u32| record(sig, id, &[
        sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]),
        sub(b"LVLO", [1u16.to_le_bytes().to_vec(), vec![0; 2], actor.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), vec![0; 2]].concat()),
    ]);
    let placed = |sig, id: u32, base: u32| {
        let mut fields = vec![
            sub(b"EDID", z(&format!("Ref{id:X}"))),
            sub(b"NAME", base.to_le_bytes().to_vec()),
            sub(b"DATA", vec![0; 24]),
        ];
        if id == 0x301 {
            fields.push(sub(b"XMRC", 0x310u32.to_le_bytes().to_vec()));
        }
        record(sig, id, &fields)
    };
    let refs = [placed(b"ACHR", 0x301, 0x801), placed(b"ACHR", 0x302, 0x811),
        placed(b"ACRE", 0x303, 0x802), placed(b"ACRE", 0x304, 0x812),
        placed(b"REFR", 0x310, 0x820), placed(b"REFR", 0x311, 0x821)].concat();
    let cell = [record(b"CELL", 0x200, &[sub(b"DATA", vec![1])]), group(0x200u32.to_le_bytes(), 6, &group(0x200u32.to_le_bytes(), 8, &refs))].concat();
    let item = |id: u32| record(b"MISC", id, &[
        sub(b"EDID", z(&format!("Item{id:X}"))), sub(b"FULL", z(&format!("Test item {id:X}"))),
        sub(b"DATA", [5i32.to_le_bytes(), 1f32.to_le_bytes()].concat()),
    ]);
    [record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        top(b"NPC_", &[actor(b"NPC_", FormId::PLAYER_BASE.0), actor(b"NPC_", 0x801)].concat()),
        top(b"CREA", &actor(b"CREA", 0x802)), top(b"LVLN", &list(b"LVLN", 0x811, 0x801)), top(b"LVLC", &list(b"LVLC", 0x812, 0x802)),
        top(b"CONT", &[record(b"CONT", 0x820, &[inventory(0x902)]), record(b"CONT", 0x821, &[inventory(0x903)])].concat()),
        top(b"MISC", &[item(0x901), item(0x902), item(0x903)].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ].concat()
}

pub(crate) fn classic_merchant_world() -> (crate::script::ScriptState, SimState) {
    let mut bytes = fixture();
    bytes.extend(top(b"MISC", &record(b"MISC", model::CAPS.0, &[sub(b"EDID", z("Caps")), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())])));
    let topic = 0xa01u32;
    let info = 0xa02u32;
    let info_record = record(b"INFO", info, &[sub(b"TRDT", vec![0; 24]), sub(b"NAM1", z("{smiles} Welcome back."))]);
    bytes.extend(top(b"DIAL", &[record(b"DIAL", topic, &[]), group(topic.to_le_bytes(), 7, &info_record)].concat()));
    bytes.extend(top(
        b"MESG",
        &record(b"MESG", 0xb01, &[sub(b"EDID", z("BarterTutorial")), sub(b"DESC", z("Example tutorial."))]),
    ));
    let plugins = [Plugin::parse(&bytes, "ClassicMerchant.esm".into()).unwrap()];
    let mut script = crate::script::ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let forms = rt.game.world.forms;
    let refs = rt.game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    (script, sim)
}

#[test]
fn classic_barter_opens_the_vendor_stock_and_cancel_resumes_the_same_choices() {
    use crate::dialogue::{list_id, observe_classic};
    use crate::dialogue_touch::classic_state::{request, State as Classic};
    use fnv_game::dialogue::{Choice, Conversation, Line};

    let (mut script, sim) = classic_merchant_world();
    let rt = script.rt.as_mut().unwrap();
    let topic = 0xa01;
    let info = 0xa02;
    let merchant = FormId(0x301);
    let choice = Choice { topic: FormId(topic), info: FormId(info), chars: 1, prompt: false, goodbye: false, darkened: false, challenge: None, dumb: false };
    rt.game.dialogue = Some(Conversation {
        actor: merchant, through: None,
        line: Some(Line { topic: FormId(topic), info: FormId(info), response: 0, remaining: 1.0 }),
        choices: vec![choice], topic_list: true, lines: 1, then: None, ending: false,
    });
    let mut classic = Classic::default();
    observe_classic(&mut classic, &rt.game);
    assert_eq!(classic.spoken.as_deref(), Some("Welcome back."));
    assert!(classic.speaking);
    let spoken_list = list_id(&rt.game);
    request(&mut rt.game, spoken_list.as_ref());
    assert!(rt.game.barter_requests.is_empty());
    rt.game.dialogue.as_mut().unwrap().line = None;
    observe_classic(&mut classic, &rt.game);
    assert_eq!(classic.spoken.as_deref(), Some("Welcome back."));
    assert!(!classic.speaking);

    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Dialogue)).init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>().init_resource::<PromptKeys>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>().add_message::<MenuInput>()
        .add_message::<RefChanged>().add_message::<ItemUsed>().add_message::<crate::ui_sounds::UiSound>()
        .add_message::<crate::crime::ItemsTaken>().add_message::<crate::pickpocket::Pickpocketed>()
        .add_systems(Update, (scripts_open_barter, open_menus, apply_input).chain());
    use crate::dialogue_touch::appearance::{Appearance, Theme};
    use crate::dialogue_touch::classic_state::refresh_fixture;
    app.insert_resource(classic).insert_resource(Appearance { theme: Theme::ClassicGlass, ..Default::default() });
    app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, model::CAPS, 11).unwrap();
    refresh_fixture(app.world_mut());
    assert_eq!(app.world().resource::<Classic>().caps, Some(11));
    assert_eq!(app.world().resource::<Classic>().barter.as_ref().unwrap().merchant, merchant.0);
    let offered = app.world_mut().resource_scope(|world, mut script: Mut<crate::script::ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            let g = &mut rt.game;
            request(g, spoken_list.as_ref());
            assert!(g.barter_requests.is_empty());
            let list = list_id(g).unwrap();
            g.extra.entry(merchant).or_default().dead = true;
            request(g, Some(&list));
            assert!(g.barter_requests.is_empty());
            g.extra.entry(merchant).or_default().dead = false;
            g.dialogue.as_mut().unwrap().actor = FormId(0x302);
            let non_merchant_list = list_id(g).unwrap();
            request(g, Some(&non_merchant_list));
            assert!(g.barter_requests.is_empty());
            g.dialogue.as_mut().unwrap().actor = merchant;
            request(g, Some(&list));
            request(g, Some(&list));
            assert_eq!(g.barter_requests.len(), 1);
            list
        })
    });
    app.update();
    let menu = app.world().resource::<ActiveMenu>().0.as_ref().unwrap();
    assert_eq!(menu.mode, Mode::Barter(merchant));
    assert_eq!(menu.trade.as_ref().unwrap().stock, FormId(0x310));
    app.world_mut().write_message(MenuInput(Command::Close));
    app.update();
    assert!(app.world().resource::<ActiveMenu>().0.is_none());
    refresh_fixture(app.world_mut());
    assert_eq!(app.world().resource::<Classic>().caps, Some(11));
    app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, model::CAPS, 4).unwrap();
    refresh_fixture(app.world_mut());
    assert_eq!(app.world().resource::<Classic>().caps, Some(15));
    app.insert_resource(SimState::over_placed([]));
    refresh_fixture(app.world_mut());
    assert_eq!(app.world().resource::<Classic>().caps, None);
    let mut classic = app.world_mut().remove_resource::<Classic>().unwrap();
    let mut script = app.world_mut().resource_mut::<crate::script::ScriptState>();
    let g = &mut script.rt.as_mut().unwrap().game;
    assert!(g.menu.is_none());
    assert_eq!(list_id(g).as_ref(), Some(&offered));
    observe_classic(&mut classic, g);
    assert_eq!(classic.spoken.as_deref(), Some("Welcome back."));
    g.dialogue_serial += 1;
    observe_classic(&mut classic, g);
    assert!(classic.spoken.is_none());
    g.dialogue.as_mut().unwrap().line = Some(Line { topic: FormId(topic), info: FormId(info), response: 0, remaining: 1.0 });
    observe_classic(&mut classic, g);
    assert_eq!(classic.spoken.as_deref(), Some("Welcome back."));
    let conversation = g.dialogue.as_mut().unwrap();
    conversation.actor = FormId(0x302);
    conversation.line = None;
    observe_classic(&mut classic, g);
    assert!(classic.spoken.is_none());
    g.dialogue = None;
    observe_classic(&mut classic, g);
    assert!(classic.barter.is_none() && classic.caps.is_none() && !classic.speaking);
}

#[test]
fn classic_trade_resumes_barter_after_callback_tutorial_and_revalidates_on_release() {
    use bevy::input::touch::{TouchInput, TouchPhase};
    use crate::dialogue_touch::classic_state::State as Classic;
    use fnv_game::dialogue::{Choice, Conversation};

    crate::dialogue_touch::classic_presenter::with_barter_surface(|mut app, window| {
        let (mut script, mut sim) = classic_merchant_world();
        let merchant = FormId(0x301);
        let rt = script.rt.as_mut().unwrap();
        rt.game.dialogue = Some(Conversation {
            actor: merchant, through: None, line: None,
            choices: vec![Choice { topic: FormId(0xa01), info: FormId(0xa02), chars: 1,
                prompt: false, goodbye: false, darkened: false, challenge: None, dumb: false }],
            topic_list: true, lines: 1, then: None, ending: false,
        });
        install_barter_tutorial_handler(&mut rt.game);
        let list = crate::dialogue::list_id(&rt.game).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, model::CAPS, 19).unwrap();
        let mut phys = crate::phys::PhysState::default();
        let _ = phys.place_player([0.; 3], 48., 400.);
        app.insert_resource(script).insert_resource(sim).insert_resource(phys)
            .init_resource::<ActiveMenu>().init_resource::<FreshMenu>().init_resource::<PromptKeys>()
            .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
            .add_message::<OpenInventory>().add_message::<OpenBarter>().add_message::<MenuInput>()
            .add_message::<RefChanged>().add_message::<ItemUsed>().add_message::<crate::ui_sounds::UiSound>()
            .add_message::<crate::crime::ItemsTaken>().add_message::<crate::pickpocket::Pickpocketed>()
            .add_systems(Update, (scripts_open_barter, open_menus, apply_input).chain()
                .in_set(crate::PlaySet::Ui).before(crate::dialogue_menu::DrawMenu));
        crate::dialogue::install_classic_input_fixture(&mut app);
        let settle = |app: &mut App| { for _ in 0..6 { app.update(); } };
        let button = |app: &mut App| {
            let mut query = app.world_mut().query::<(&Name, &ComputedNode, &UiGlobalTransform)>();
            let mut buttons = query.iter(app.world()).filter(|(name, _, _)| name.as_str() == "Classic Trade button");
            let (_, node, transform) = buttons.next().expect("Classic painted the enabled Trade button");
            assert!(buttons.next().is_none(), "one Trade target");
            assert!(node.size().min_element() >= 47.99);
            transform.transform_point2(Vec2::ZERO)
        };
        let event = |app: &mut App, id, phase, position| {
            app.world_mut().write_message(TouchInput { window, id, phase, position, force: None });
            app.update();
        };
        settle(&mut app);
        let point = button(&mut app);
        event(&mut app, 81, TouchPhase::Started, point);
        assert!(app.world().resource::<ActiveMenu>().0.is_none());
        {
            let mut script = app.world_mut().resource_mut::<crate::script::ScriptState>();
            script.rt.as_mut().unwrap().game.extra.entry(merchant).or_default().dead = true;
        }
        event(&mut app, 81, TouchPhase::Ended, point);
        assert!(app.world().resource::<ActiveMenu>().0.is_none());
        assert!(app.world().resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu.is_none());
        {
            let mut script = app.world_mut().resource_mut::<crate::script::ScriptState>();
            script.rt.as_mut().unwrap().game.extra.entry(merchant).or_default().dead = false;
        }
        settle(&mut app);
        let point = button(&mut app);
        event(&mut app, 82, TouchPhase::Started, point);
        assert!(app.world().resource::<ActiveMenu>().0.is_none());
        event(&mut app, 82, TouchPhase::Ended, point);
        let m = app.world().resource::<ActiveMenu>().0.as_ref().expect("release opens the normal barter menu");
        assert_eq!(m.mode, Mode::Barter(merchant));
        assert_eq!(m.trade.as_ref().unwrap().stock, FormId(0x310));
        {
            let mut script = app.world_mut().resource_mut::<crate::script::ScriptState>();
            dismiss_barter_tutorial(&mut script.rt.as_mut().unwrap().game);
        }
        app.world_mut().write_message(MenuInput(Command::Close));
        settle(&mut app);
        assert!(app.world().resource::<ActiveMenu>().0.is_none());
        let script = app.world().resource::<crate::script::ScriptState>();
        let g = &script.rt.as_ref().unwrap().game;
        assert_eq!(crate::dialogue::list_id(g), Some(list));
        assert!(g.menu.is_none() && g.barter_requests.is_empty());
        assert_eq!(app.world().resource::<Classic>().caps, Some(19));
        button(&mut app);
    });
}

/// A companion's inventory its line asked for opens over the conversation and gives it back
/// when closed (#10060); one that cannot open is closed for the scripts too.
#[test]
fn a_companions_inventory_opens_over_the_conversation_and_closes_back_to_it() {
    use fnv_game::{dialogue::Conversation, game::menus};

    let companion = FormId(0x301);
    let app = |container: FormId| {
        let (mut script, sim) = classic_merchant_world();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.dialogue = Some(Conversation { actor: companion, through: None, line: None, choices: Vec::new(), topic_list: false, lines: 1, then: None, ending: false });
        // As `Game::open_held_container` leaves it.
        game.teammate_containers.push(container);
        game.open_menu(menus::CONTAINER);
        let mut app = App::new();
        app.insert_resource(script).insert_resource(sim)
            .insert_resource(State::new(PlayState::Dialogue)).init_resource::<NextState<PlayState>>()
            .init_resource::<ActiveMenu>().init_resource::<FreshMenu>().init_resource::<PromptKeys>()
            .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
            .add_message::<OpenInventory>().add_message::<OpenBarter>().add_message::<MenuInput>()
            .add_message::<RefChanged>().add_message::<ItemUsed>().add_message::<crate::ui_sounds::UiSound>()
            .add_message::<crate::crime::ItemsTaken>().add_message::<crate::pickpocket::Pickpocketed>()
            .add_systems(Update, (scripts_open_teammate_containers, open_menus, apply_input).chain());
        app.update();
        app
    };
    let menu = |app: &App| app.world().resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu;
    let mut talk = app(companion);
    assert_eq!(talk.world().resource::<ActiveMenu>().0.as_ref().map(|m| m.mode), Some(Mode::Container(companion)));
    assert_eq!(menu(&talk), Some(menus::CONTAINER));
    assert!(matches!(talk.world().resource::<NextState<PlayState>>(), NextState::Unchanged), "still the conversation");
    talk.world_mut().write_message(MenuInput(Command::Close));
    talk.update();
    assert!(talk.world().resource::<ActiveMenu>().0.is_none());
    assert_eq!(menu(&talk), None, "the conversation goes on");
    talk.update();
    assert!(talk.world().resource::<ActiveMenu>().0.is_none(), "it does not open again");
    // No such reference: nothing opens, and the conversation is not left waiting.
    let gone = app(FormId(0x999));
    assert!(gone.world().resource::<ActiveMenu>().0.is_none());
    assert_eq!(menu(&gone), None);
}

const BARTER_OPENS: &str = "HUDMainMenu/_BarterOpens";

fn install_barter_tutorial_handler(game: &mut fnv_game::Game<'_>) {
    use fnv_game::game::RunCtx;
    use fnv_script::vm::XVal;

    let files = fnv_ui::MemSource::default().with(
        "hud.xml",
        r#"<menu name="HUDMainMenu"><_BarterOpens>0</_BarterOpens></menu>"#,
    );
    game.ui_tree.load_menu(&files, "hud.xml").unwrap();
    let setup = r#"Begin Function {}
        SetFunctionValue (SetOnMenuOpenEventHandler (Begin Function {int menu}
            SetUIFloat "HUDMainMenu/_BarterOpens" ((GetUIFloat "HUDMainMenu/_BarterOpens") + 1)
            ShowTutorialMenu BarterTutorial
        End) 1 1053)
    End"#;
    assert_eq!(game.run_query(setup, RunCtx::default()).unwrap(), XVal::Num(1.0));
}

fn dismiss_barter_tutorial(game: &mut fnv_game::Game<'_>) {
    use fnv_game::game::menus;

    assert_eq!(game.ui_tree.get_float(BARTER_OPENS), Some(1.0));
    assert_eq!(game.top_menu(), Some(menus::TUTORIAL));
    assert_eq!(game.menu_under, Some(menus::BARTER));

    assert_eq!(game.close_menu(), Some(menus::TUTORIAL));
    assert_eq!(game.top_menu(), Some(menus::BARTER));
    assert_eq!(game.menu_under, None);
    assert_eq!(game.ui_tree.get_float(BARTER_OPENS), Some(1.0));
}

#[test]
fn scripted_barter_open_acknowledgement_keeps_the_callback_tutorial_on_top() {
    use fnv_game::game::{menus, RunCtx};

    let (mut script, sim) = classic_merchant_world();
    let merchant = FormId(0x301);
    let game = &mut script.rt.as_mut().unwrap().game;
    install_barter_tutorial_handler(game);
    game.run_query(
        "Begin Function {}\nShowBarterMenu 0\nEnd",
        RunCtx { self_ref: Some(merchant), ..Default::default() },
    ).unwrap();
    assert_eq!(game.ui_tree.get_float(BARTER_OPENS), Some(1.0));
    assert_eq!(game.top_menu(), Some(menus::TUTORIAL));
    assert_eq!(game.menu_under, Some(menus::BARTER));

    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing)).init_resource::<NextState<PlayState>>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>()
        .add_systems(Update, (scripts_open_barter, open_menus).chain());
    app.update();

    let model = app.world().resource::<ActiveMenu>().0.as_ref().unwrap();
    assert_eq!(model.mode, Mode::Barter(merchant));
    let mut script = app.world_mut().resource_mut::<crate::script::ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    assert!(game.barter_requests.is_empty());
    dismiss_barter_tutorial(game);
}

fn barter_tutorial_input_app() -> App {
    use fnv_game::game::{RunCtx, menus};

    let (mut script, mut sim) = classic_merchant_world();
    let merchant = FormId(0x301);
    let player = FormId::PLAYER_REF;
    let item = FormId(0x901);
    sim.world.remove_item(player, item, i32::MAX).unwrap();
    sim.world.add_item(player, item, 1).unwrap();
    let game = &mut script.rt.as_mut().unwrap().game;
    install_barter_tutorial_handler(game);
    game.run_query(
        "Begin Function {}\nShowBarterMenu 0\nEnd",
        RunCtx { self_ref: Some(merchant), ..Default::default() },
    ).unwrap();

    let mut app = App::new();
    app.insert_resource(script).insert_resource(sim)
        .insert_resource(State::new(PlayState::Playing)).init_resource::<NextState<PlayState>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<WheelHold>()
        .add_message::<CursorMoved>()
        .init_resource::<crate::tutorial_menu::TutorialView>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>().init_resource::<PromptKeys>()
        .add_message::<MouseWheel>().add_message::<crate::tutorial_menu::TutorialInput>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>().add_message::<MenuInput>()
        .add_message::<RefChanged>().add_message::<ItemUsed>().add_message::<crate::ui_sounds::UiSound>()
        .add_message::<crate::crime::ItemsTaken>().add_message::<crate::pickpocket::Pickpocketed>()
        .configure_sets(Update, (WheelHoldSet, PlaySet::Scripts, PlaySet::Ui).chain())
        .add_systems(Update, wheel_hold.in_set(WheelHoldSet))
        .add_systems(Update, (
            crate::tutorial_menu::keys,
            |mut script: ResMut<crate::script::ScriptState>, mut sim: ResMut<SimState>| {
                crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                    rt.game.tick();
                    rt.finish_answer();
                });
            },
        ).chain().in_set(PlaySet::Scripts))
        .add_systems(Update, (scripts_open_barter, open_menus, quantity_keys, menu_keys, menu_mouse, apply_input)
            .chain().in_set(PlaySet::Ui));
    app.update();
    app.insert_resource(State::new(PlayState::Menu));
    let model = app.world().resource::<ActiveMenu>().0.as_ref().unwrap();
    assert_eq!(model.mode, Mode::Barter(merchant));
    assert_eq!(model.selected_row(Side::Player).map(|row| row.item), Some(item));
    let script = app.world().resource::<crate::script::ScriptState>();
    assert_eq!(script.rt.as_ref().unwrap().game.top_menu(), Some(menus::TUTORIAL));
    app
}

#[test]
fn tutorial_enter_resumes_barter_and_a_later_press_offers_the_item() {
    use fnv_game::{game::menus, trace::EventKind};

    let mut app = barter_tutorial_input_app();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
    app.update();
    let game = &app.world().resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(game.top_menu(), Some(menus::BARTER));
    assert_eq!(game.ui_tree.get_float(BARTER_OPENS), Some(1.0));
    let closed: Vec<_> = game.events.iter().filter_map(|event| match event.kind {
        EventKind::MenuClosed { menu } => Some(menu),
        _ => None,
    }).collect();
    assert_eq!(closed, [menus::TUTORIAL]);
    let model = app.world().resource::<ActiveMenu>().0.as_ref().unwrap();
    assert!(model.quantity.is_none());
    assert!(model.trade.as_ref().unwrap().offered.iter().all(|side| side.is_empty()));

    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset(KeyCode::Enter);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
    app.update();
    let model = app.world().resource::<ActiveMenu>().0.as_ref().unwrap();
    let offered = &model.trade.as_ref().unwrap().offered[Side::Player as usize];
    assert_eq!(offered.len(), 1);
    assert_eq!(offered.values().copied().sum::<i32>(), 1);
}

#[test]
fn tutorial_dismissal_wheel_does_not_hold_or_complete_a_barter_step() {
    use fnv_game::game::menus;

    let mut app = barter_tutorial_input_app();
    let window = app.world_mut().spawn_empty().id();
    let half_step = MouseWheel {
        unit: MouseScrollUnit::Pixel,
        x: 0.0,
        y: -10.0,
        window,
        phase: bevy::input::touch::TouchPhase::Moved,
    };
    let mut commands = app.world().resource::<Messages<MenuInput>>().get_cursor_current();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
    app.world_mut().write_message(half_step);
    app.update();
    let game = &app.world().resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(game.top_menu(), Some(menus::BARTER));
    assert!(!app.world().resource::<WheelHold>().held());
    assert_eq!(commands.read(app.world().resource::<Messages<MenuInput>>()).count(), 0);

    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset(KeyCode::Enter);
    app.world_mut().write_message(half_step);
    app.update();
    assert!(app.world().resource::<WheelHold>().held());
    assert_eq!(commands.read(app.world().resource::<Messages<MenuInput>>()).count(), 0);
}
