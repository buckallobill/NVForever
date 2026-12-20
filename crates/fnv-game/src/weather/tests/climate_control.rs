//! ClimateControl's presence gate and the outgoing-weather bridge contract.

use super::*;

#[test]
fn climate_control_passes_the_runtime_presence_gate() {
    let (data, forms, refs) = build_game_data(false);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut game = Game::new(&data, world, GameConfig { strict: true, ..Default::default() });
    assert_eq!(query(&mut game, r#"IsPluginInstalled "ClimateControl""#), XVal::Num(1.0));
    assert_eq!(
        query(&mut game, r#"GetPluginVersion "ClimateControl""#),
        XVal::Num(9999.0),
    );
}

fn expect_outgoing(game: &mut Game, id: u32) {
    let named = crate::nvse::call(game, &Default::default(), "getoutgoingweather", None, &[]);
    assert_eq!(named, Some(Ok(XVal::Ref(id))));
    // run_query compiles source to SCDA and decodes it before executing the UDF.
    assert_eq!(query(game, "GetOutgoingWeather"), XVal::Ref(id));
}

#[test]
fn outgoing_weather_agrees_for_named_and_compiled_calls_at_transition_edges() {
    let (data, forms, refs) = build_game_data(false);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut game = Game::new(&data, world, GameConfig { strict: true, ..Default::default() });
    let first = FormId(0x15e);
    let second = FormId(0x1237d7);

    expect_outgoing(&mut game, 0);
    game.set_shown_weather(first, false);
    game.set_shown_weather_sample(1.0, 1, true);
    expect_outgoing(&mut game, 0);
    // Request alone does not alter the current or previous displayed sky.
    game.run_source("SetWeather NVGoodspringsWeather", Default::default()).unwrap();
    assert_eq!(game.take_weather_request().unwrap().weather, second);
    expect_outgoing(&mut game, 0);

    game.set_shown_weather(second, false);
    game.set_shown_weather_sample(0.0, 1, false);
    expect_outgoing(&mut game, first.0);
    game.set_shown_weather(second, false);
    game.set_shown_weather_sample(0.5, 1, false);
    expect_outgoing(&mut game, first.0);
    game.set_shown_weather(second, false);
    game.set_shown_weather_sample(1.0, 1, true);
    expect_outgoing(&mut game, first.0);
    game.set_shown_weather(first, false);
    game.set_shown_weather_sample(1.0, 1, true);
    expect_outgoing(&mut game, second.0);
}
