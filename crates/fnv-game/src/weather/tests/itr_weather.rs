use super::*;

#[test]
fn confirmed_weather_changes_report_old_and_new_once_per_form() {
    let (data, forms, refs) = build_game_data(true);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..Default::default() });
    g.run_source(r#"SetEventHandler "ITR:OnWeatherChange" (Begin Function {ref oldWeather, ref newWeather}
PrintC "%i|%i" oldWeather newWeather
End)"#, Default::default()).unwrap();

    g.run_source("ForceWeather NVDefaultWeather", Default::default()).unwrap();
    let request = g.take_weather_request().unwrap();
    assert!(request.instant);
    g.set_shown_weather(request.weather, false);
    g.tick();
    assert!(g.console_out.is_empty());

    g.run_source("SetWeather NVGoodspringsWeather", Default::default()).unwrap();
    let request = g.take_weather_request().unwrap();
    assert!(!request.instant);
    assert!(g.console_out.is_empty());
    g.set_shown_weather(request.weather, false);
    g.set_shown_weather(request.weather, true);
    g.tick();
    assert_eq!(g.console_out, ["00064609|001237D7"]);

    g.set_shown_weather(NV_DEFAULT_WEATHER, false);
    g.tick();
    assert_eq!(g.console_out, ["00064609|001237D7", "001237D7|00064609"]);
}

#[test]
fn unregistered_changes_are_not_queued_and_filters_use_the_weather_forms() {
    let (data, forms, refs) = build_game_data(true);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..Default::default() });
    let other = FormId(0x0012_37D7);
    g.set_shown_weather(other, false);
    assert!(g.weather.itr_changes.is_empty());
    assert_eq!(g.weather.outgoing, Some(NV_DEFAULT_WEATHER));
    g.run_source(r#"SetEventHandlerAlt "ITR:OnWeatherChange" (Begin Function {ref oldWeather, ref newWeather}
PrintC "%i|%i" oldWeather newWeather
End) 2::NVGoodspringsWeather"#, Default::default()).unwrap();
    g.set_shown_weather(NV_DEFAULT_WEATHER, false);
    g.tick();
    assert!(g.console_out.is_empty());
    g.set_shown_weather(other, false);
    g.tick();
    assert_eq!(g.console_out, ["00064609|001237D7"]);
}


#[test]
fn first_sky_report_differing_from_default_establishes_the_event_baseline() {
    let (data, forms, refs) = build_game_data(true);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..Default::default() });
    let other = FormId(0x0012_37D7);
    assert_eq!(g.weather.shown, Some(NV_DEFAULT_WEATHER));
    g.run_source(r#"SetEventHandler "ITR:OnWeatherChange" (Begin Function {ref oldWeather, ref newWeather}
PrintC "%i|%i" oldWeather newWeather
End)"#, Default::default()).unwrap();

    g.set_shown_weather(other, false);
    g.tick();
    assert!(g.console_out.is_empty());

    g.set_shown_weather(NV_DEFAULT_WEATHER, false);
    g.tick();
    assert_eq!(g.console_out, ["001237D7|00064609"]);
}
