use super::*;
use crate::sim::test_world::placed;
use bevy::input::touch::TouchPhase;
use crate::pipboy::data::touch_map::tests as ui;

const FROM: FormId = FormId(0x900);
const TO: FormId = FormId(0x901);
const MARKER: u32 = 0xF811;
const ARRIVAL: u32 = 0x911;
const FEET: [f32; 3] = [5000.0, 0.0, 16.0];
const WORLD: u32 = 1;

const RELINKED: u32 = 0x912;
const RELINKED_FEET: [f32; 3] = [6000.0, 0.0, 16.0];

fn scenario(handler: Option<&str>) -> (usize, usize, [f32; 3], Option<FormId>, f32, Vec<String>) {
    scenario_relinked(handler, false)
}

/// `relink`: a script's SetLinkedReference moved the marker's link to `RELINKED`.
fn scenario_relinked(handler: Option<&str>, relink: bool) -> (usize, usize, [f32; 3], Option<FormId>, f32, Vec<String>) {
    let mut refs = fnv_sim::RefTable::default();
    refs.cell_world.insert(TO, FormId(WORLD));
    let mut target = placed(MARKER, 0x10);
    target.linked = Some(FormId(ARRIVAL));
    let mut arrival = placed(ARRIVAL, 0x810);
    arrival.cell = Some(TO);
    arrival.pos = FEET;
    refs.refs.insert(target.id, target);
    refs.refs.insert(arrival.id, arrival);
    let mut relinked = placed(RELINKED, 0x810);
    relinked.cell = Some(TO);
    relinked.pos = RELINKED_FEET;
    refs.refs.insert(relinked.id, relinked);
    let refs = Box::leak(Box::new(refs));
    let mut forms = fnv_sim::FormStore::default();
    let base_sim = crate::sim::test_world::sim(Vec::new(), Vec::new());
    forms.bases.clone_from(&base_sim.forms.bases);
    for (i, (name, value)) in [("GameYear", 2281.0), ("GameMonth", 9.0), ("GameDay", 1.0), ("GameHour", 8.0), ("GameDaysPassed", 0.0)].into_iter().enumerate() {
        let id = FormId(0xA00 + i as u32);
        forms.edids.insert(name.to_ascii_lowercase(), id);
        forms.globals.insert(id, value);
    }
    let forms = Box::leak(Box::new(forms));
    let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
    sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FROM);
    let mut phys = PhysState::default();
    let mut player = phys.world.add_character(0, Default::default(), [0.0; 3]);
    player.grounded = true;
    phys.player = Some(player);
    let mut script = ScriptState::over_no_plugins();
    if relink {
        script.rt.as_mut().unwrap().game.jip2.links.insert(FormId(MARKER), FormId(RELINKED));
    }
    if let Some(line) = handler {
        script.rt.as_mut().unwrap().game.run_source(&format!(r#"SetEventHandler "ITR:OnPreFastTravel" (begin function {{ref rPlayer, ref rMarker, ref rWorld, float fDistance}}
PrintC "%i|%i|%i|%g" rPlayer rMarker rWorld fDistance
{line}
end)"#), Default::default()).unwrap();
    }
    let (mut app, window) = ui::scene(super::super::WORLD, 1.0, 1.0);
    app.insert_resource(sim).insert_resource(phys).insert_resource(script)
        .insert_resource(State::new(PlayState::Menu))
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .init_resource::<crate::hitvol::HitVolumes>()
        .init_resource::<Pending>()
        .add_message::<FastTravelGo>()
        .add_message::<TravelRequest>().add_message::<HourPassed>()
        .add_systems(Update, systems().after(super::super::draw));
    let centre = ui::shown(&app).window.center();
    let point = ui::raw_point(&mut app, centre);
    ui::edge(&mut app, window, 50, TouchPhase::Started, point);
    ui::edge(&mut app, window, 50, TouchPhase::Ended, point);
    app.update();
    let state = app.world().resource::<DataState>();
    assert!(matches!(state.popup.as_ref().unwrap().ask, Ask::Travel(MARKER)));
    assert!(app.world().resource::<Messages<FastTravelGo>>().is_empty());

    app.world_mut().write_message(MenuInput(Command::One));
    app.update();
    // The confirmation and approval run while the map remains open. The real
    // departure system waits for the menu close to take effect.
    assert!(app.world().resource::<Messages<TravelRequest>>().is_empty());
    let accepted = app.world_mut().resource_mut::<Messages<MenuInput>>().drain()
        .filter(|input| matches!(input.0, Command::Close)).count();
    app.insert_resource(State::new(PlayState::Playing));
    app.update();
    let travels = app.world_mut().resource_mut::<Messages<TravelRequest>>().drain().count();
    let sim = app.world().resource::<SimState>();
    let player = sim.world.peek(FormId::PLAYER_REF).unwrap();
    let script = app.world().resource::<ScriptState>();
    (travels, accepted, player.pos, player.cell, sim.world.calendar().unwrap().hour, script.rt.as_ref().unwrap().game.console_out.clone())
}

#[test]
fn itr_pre_fast_travel_veto_leaves_the_player_and_clock_in_place() {
    let (travels, accepted, pos, cell, hour, log) = scenario(Some("SetFunctionValue 0"));
    assert_eq!((travels, accepted, pos, cell, hour), (0, 0, [0.0; 3], Some(FROM), 8.0));
    assert_eq!(log, ["00000014|0000F811|00000001|5000"]);
}

#[test]
fn itr_pre_fast_travel_void_and_nonzero_match_the_no_listener_trip() {
    let (travels, accepted, pos, cell, hour, log) = scenario(None);
    assert_eq!((travels, accepted, pos, cell), (1, 1, FEET, Some(TO)));
    assert!(hour > 8.0);
    assert!(log.is_empty());
    for handler in ["", "SetFunctionValue 1"] {
        let result = scenario(Some(handler));
        assert_eq!((result.0, result.1, result.2, result.3, result.4), (travels, accepted, pos, cell, hour));
        assert_eq!(result.5, ["00000014|0000F811|00000001|5000"]);
    }
}

/// A marker whose link a script moved with SetLinkedReference sends the player (and the
/// teammates brought beside them) to the new link, not the record's (#7058).
#[test]
fn fast_travel_arrives_at_set_linked_reference_link() {
    let (travels, accepted, pos, cell, _, _) = scenario_relinked(None, true);
    assert_eq!((travels, accepted, pos, cell), (1, 1, RELINKED_FEET, Some(TO)));
}
