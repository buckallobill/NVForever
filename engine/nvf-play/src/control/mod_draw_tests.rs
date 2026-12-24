//! A code mod's SetWeaponOut in the engine ([`take_mod_draw`]): the weapon comes out where
//! the player could draw it, and nowhere else.
use super::*;
use crate::furniture::PlayerSeat;
use crate::script::ScriptState;
use crate::vats_mode::{Phase, VatsMode};

fn app() -> App {
    let mut app = App::new();
    app.insert_resource(ScriptState::over_no_plugins())
        .insert_resource(State::new(PlayState::Playing))
        .init_resource::<PlayerControl>()
        .init_resource::<ControlLocks>()
        .init_resource::<PlayerSeat>()
        .add_systems(Update, (tell_scripts, take_mod_draw).chain());
    app
}

/// What a mod's SetWeaponOut 1 files in the game.
fn ask(app: &mut App) {
    app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.hud.draw_ask = true;
}

fn out(app: &App) -> bool {
    app.world().resource::<PlayerControl>().weapon_out
}

#[test]
fn a_mod_draws_the_players_weapon_once() {
    let mut app = app();
    app.update();
    assert!(!out(&app), "nothing without an ask");
    ask(&mut app);
    app.update();
    assert!(out(&app));
    // Put away by the player: it stays away.
    app.world_mut().resource_mut::<PlayerControl>().weapon_out = false;
    app.update();
    assert!(!out(&app));
}

#[test]
fn a_draw_asked_after_a_holster_in_one_frame_wins() {
    let mut app = app();
    app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
    app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.hud.weapon_asks.push((fnv_sim::FormId::PLAYER_REF, false));
    ask(&mut app);
    app.update();
    assert!(out(&app));
}

#[test]
fn a_mod_draws_nothing_where_the_player_cannot() {
    let held = |attached| PlayerSeat { hold: Some([0.0; 3]), attached, seated: true, ..Default::default() };
    type Set = Box<dyn Fn(&mut App)>;
    let cases: [(&str, Set); 6] = [
        ("a menu", Box::new(|a| { a.insert_resource(State::new(PlayState::Menu)); })),
        ("a conversation", Box::new(|a| { a.insert_resource(State::new(PlayState::Dialogue)); })),
        ("fighting controls off", Box::new(|a| a.world_mut().resource_mut::<ControlLocks>().fighting = true)),
        ("on furniture", Box::new(move |a| { a.insert_resource(held(false)); })),
        ("V.A.T.S.", Box::new(|a| { a.insert_resource(VatsMode::for_test_classic(Phase::Marking, None)); })),
        ("restrained", Box::new(|a| {
            let mut script = a.world_mut().resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().game.extra.entry(fnv_sim::FormId::PLAYER_REF).or_default().restrained = true;
        })),
    ];
    for (what, set) in cases {
        let mut app = app();
        set(&mut app);
        ask(&mut app);
        app.update();
        assert!(!out(&app), "{what}");
        // Dropped: it does not come out later.
        app.insert_resource(State::new(PlayState::Playing)).insert_resource(PlayerSeat::default()).insert_resource(ControlLocks::default());
        app.insert_resource(VatsMode::default());
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(fnv_sim::FormId::PLAYER_REF).or_default().restrained = false;
        app.update();
        assert!(!out(&app), "{what}: not kept");
    }
    // A mount a mod attached the player to keeps the weapon usable.
    let mut app = app();
    app.insert_resource(held(true));
    ask(&mut app);
    app.update();
    assert!(out(&app));
}
