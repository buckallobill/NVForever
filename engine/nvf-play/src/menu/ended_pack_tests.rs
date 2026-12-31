//! A guest's companion pack goes down with its exchange, through the real open, command and
//! exchange systems.
use super::*;
use crate::coop_companions::{CoopCompanionsPlugin, Msg};
use crate::coop_tables::{game, Tables};
use crate::corner_messages::CornerMessages;
use crate::sim::test_world::{item_base, placed, sim};
use fnv_game::coop_companions::Request;
use std::time::Duration;

const ACTOR: FormId = FormId(0x301);
const ONE: FormId = FormId(0x302);
const STACK: FormId = FormId(0x303);

/// The guest has the pack open on one `ONE` and eight `STACK`.
fn open_pack() -> App {
    let named = |id: FormId, name: &str| {
        let mut base = item_base(id.0);
        base.name = Some(name.into());
        base
    };
    let state = sim(vec![named(ONE, "Token"), named(STACK, "Parcel")], vec![placed(ACTOR.0, FormId::PLAYER_BASE.0)]);
    let mut script = crate::script::ScriptState::over_no_plugins();
    script.rt.as_mut().unwrap().game.coop_view.out.push(Request::Inventory { actor: ACTOR });
    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .insert_state(PlayState::Playing)
        .init_resource::<Time<Real>>()
        .insert_resource(script)
        .insert_resource(state)
        .insert_resource(Tables { on: true, me: Some(1), ..Default::default() })
        .init_resource::<CornerMessages>()
        .init_resource::<ActiveMenu>().init_resource::<FreshMenu>().init_resource::<PromptKeys>()
        .add_message::<OpenContainer>().add_message::<crate::pickpocket::OpenPickpocket>()
        .add_message::<OpenInventory>().add_message::<OpenBarter>().add_message::<MenuInput>()
        .add_message::<RefChanged>().add_message::<ItemUsed>().add_message::<crate::ui_sounds::UiSound>()
        .add_message::<crate::crime::ItemsTaken>().add_message::<crate::pickpocket::Pickpocketed>()
        .add_plugins(CoopCompanionsPlugin)
        .add_systems(Update, (scripts_open_teammate_containers, open_menus, (close_ended_pack, apply_input.in_set(MenuCommands)).chain().run_if(menu_open)).chain().in_set(PlaySet::Ui))
        .add_systems(OnExit(PlayState::Menu), close_menu);
    app.update();
    app.world_mut().resource_mut::<Tables>().actions_out.clear();
    hear(&mut app, 1, &Msg::InvList { id: 1, refused: vec![], actor: ACTOR.0, open: true, items: vec![(ONE.0, 1), (STACK.0, 8)] });
    for _ in 0..4 {
        app.update();
    }
    assert!(open(&app).is_some_and(|m| m.companion_pack), "a living companion's pack stays open");
    assert_eq!(*app.world().resource::<State<PlayState>>().get(), PlayState::Menu);
    app
}

fn hear(app: &mut App, table: u32, msg: &Msg) {
    app.world_mut().resource_mut::<Tables>().actions_in.push((0, table, game::COMPANION, msg.encode()));
    app.update();
}

fn open(app: &App) -> Option<&MenuModel> {
    app.world().resource::<ActiveMenu>().0.as_ref()
}

fn press(app: &mut App, item: FormId) {
    let row = open(app).unwrap().list(Side::Container).rows.iter().position(|r| r.item == item).unwrap();
    app.world_mut().write_message(MenuInput(Command::Hover(Side::Container, row)));
    app.world_mut().write_message(MenuInput(Command::One));
    app.update();
}

/// The player takes `ONE`, and the page is on its way to the host.
fn take_one(app: &mut App) {
    press(app, ONE);
    app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_secs(1));
    app.update();
    let page = Msg::InvMoves { id: 2, actor: ACTOR.0, moves: vec![(ONE.0, 1, true)] };
    assert_eq!(std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out), [(0, game::COMPANION, page.encode())]);
}

fn kill(app: &mut App) {
    app.world_mut().resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.extra.entry(ACTOR).or_default().dead = true;
}

/// How many of `item` the player and the companion have.
fn held(app: &mut App, item: FormId) -> (i32, i32) {
    let world = &mut app.world_mut().resource_mut::<SimState>().world;
    (world.item_count(FormId::PLAYER_REF, item).unwrap(), world.item_count(ACTOR, item).unwrap())
}

#[test]
fn a_pack_closes_when_its_companion_dies_and_the_sent_take_still_settles_once() {
    for refused in [true, false] {
        for prompt in [true, false] {
            let mut app = open_pack();
            take_one(&mut app);
            if prompt {
                press(&mut app, STACK);
                assert!(open(&app).unwrap().quantity.is_some());
            }
            kill(&mut app);
            app.update();
            // The player goes on pressing: nothing moves and nothing is left for a later menu.
            app.world_mut().write_message(MenuInput(Command::TakeAll));
            for _ in 0..3 {
                app.update();
            }
            assert!(open(&app).is_none(), "refused {refused}, prompt {prompt}");
            assert_eq!(*app.world().resource::<State<PlayState>>().get(), PlayState::Playing);
            assert_eq!(held(&mut app, STACK), (0, 8));
            assert_eq!(held(&mut app, ONE), (0, 0), "held until the host's answer");
            let answer = if refused {
                Msg::InvRefused { id: 2, actor: ACTOR.0, moves: vec![(ONE.0, 1, true)] }
            } else {
                Msg::InvList { id: 2, refused: vec![], actor: ACTOR.0, open: false, items: vec![(STACK.0, 8)] }
            };
            for _ in 0..2 {
                hear(&mut app, 1, &answer);
                assert_eq!(held(&mut app, ONE), if refused { (0, 1) } else { (1, 0) });
                assert_eq!(held(&mut app, STACK), (0, 8));
            }
            assert!(open(&app).is_none(), "it does not open again");
        }
    }
}

#[test]
fn a_pack_closes_with_a_word_when_the_companion_has_another_leader() {
    let mut app = open_pack();
    press(&mut app, ONE);
    assert_eq!(held(&mut app, ONE), (1, 0));
    let party = Msg::Party { led: vec![(ACTOR.0, 2, 0)], perks: vec![] };
    let said = |app: &App| app.world().resource::<CornerMessages>().waiting();
    let before = said(&app);
    hear(&mut app, game::EVERYONE, &party);
    hear(&mut app, game::EVERYONE, &party);
    app.update();
    assert!(open(&app).is_none());
    assert_eq!(said(&app), before + 1, "said once");
    assert_eq!(held(&mut app, ONE), (0, 1), "the unsent take is back");
}

#[test]
fn an_ended_pack_waits_under_the_pause_menu() {
    let mut app = open_pack();
    app.insert_resource(crate::pause::Paused(true));
    kill(&mut app);
    for _ in 0..3 {
        app.update();
    }
    assert!(open(&app).is_some());
    app.world_mut().resource_mut::<crate::pause::Paused>().0 = false;
    for _ in 0..2 {
        app.update();
    }
    assert!(open(&app).is_none());
}

#[test]
fn an_ordinary_container_stays_open_without_an_exchange() {
    let mut app = open_pack();
    app.world_mut().resource_mut::<ActiveMenu>().0.as_mut().unwrap().companion_pack = false;
    kill(&mut app);
    for _ in 0..4 {
        app.update();
    }
    assert!(open(&app).is_some());
}
