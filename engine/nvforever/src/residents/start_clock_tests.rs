use super::*;
use crate::outfits::tests::{actor_forms, empty_world_data, game};
use clap::Parser;
use nvf_play::{
    PlaySet,
    script::{ScriptState, fixtures::opening_clock_app, with_world},
    sim::SimState,
};

fn calendar(app: &App) -> (f32, f32) {
    let world = &app.world().resource::<SimState>().world;
    let value = |name| {
        world
            .global(world.forms.global_by_edid(name).unwrap().0)
            .unwrap()
    };
    (value(clock::GAME_HOUR), value(clock::GAME_DAYS_PASSED))
}

fn prepare_residents(
    mut residents: ResMut<Residents>,
    mut script: ResMut<ScriptState>,
    mut sim: ResMut<SimState>,
) {
    let rt = script.rt.as_mut().unwrap();
    with_world(rt, &mut sim, |rt| {
        residents.core.prepare(&mut rt.game, false)
    });
}

fn check_start(flags: &[&str], expected: (f32, f32)) {
    let args = crate::Args::try_parse_from(
        ["nvforever", "--play", "--new-game"]
            .into_iter()
            .chain(flags.iter().copied()),
    )
    .unwrap();
    let (day, _) = crate::start_days(args.day, None, Some(5.0));
    let mut app = opening_clock_app(args.opening_clock(day), !args.no_npc_packages);
    if !args.no_npc_packages {
        let start = args.start_clock(args.hour.unwrap_or(12.0), day, 0.0);
        app.insert_resource(Residents::build(&empty_world_data(), &[], start, 80.0, true).unwrap())
            .add_systems(Update, prepare_residents.after(PlaySet::Scripts));
    }

    app.update();
    assert_eq!(
        calendar(&app),
        (6.0, 5.0),
        "startup cover holds the opening clock"
    );
    if !args.no_npc_packages {
        assert!(
            app.world().resource::<Residents>().core.prepared,
            "residents prepared during the cover"
        );
    }
    assert!(
        app.world()
            .resource::<ScriptState>()
            .rt
            .as_ref()
            .unwrap()
            .game
            .loading
    );

    app.insert_resource(nvf_play::loading::Loading::default());
    app.update();
    assert_eq!(
        calendar(&app),
        expected,
        "calendar after the opening quest ran"
    );

    // The opening override and package preparation each run once.
    {
        let mut sim = app.world_mut().resource_mut::<SimState>();
        let hour = sim.world.forms.global_by_edid(clock::GAME_HOUR).unwrap().0;
        sim.world.set_global(hour, 9.0).unwrap();
    }
    app.update();
    assert_eq!(calendar(&app), (9.0, expected.1));
}

#[test]
fn opening_clock_is_applied_after_the_script_with_residents() {
    check_start(&[], (23.0, 5.75));
    check_start(&["--hour=12"], (12.0, 5.75));
    check_start(&["--day", "8"], (23.0, 8.0));
}

#[test]
fn opening_clock_is_applied_after_the_script_without_residents() {
    check_start(&["--no-npc-packages"], (23.0, 5.75));
    check_start(&["--no-npc-packages", "--hour=12"], (12.0, 5.75));
    check_start(&["--no-npc-packages", "--day", "8"], (23.0, 8.0));
    check_start(
        &["--no-npc-packages", "--hour=12", "--day", "8"],
        (12.0, 8.0),
    );
}

#[test]
fn direct_cell_start_uses_the_launch_clock() {
    let args = crate::Args::try_parse_from(["nvforever", "--play", "--cell", "OwnedCell"]).unwrap();
    let mut forms = actor_forms(vec![]);
    let hour = FormId(0x200);
    let days = FormId(0x201);
    for (id, edid, value) in [
        (hour, clock::GAME_HOUR, 6.0),
        (days, clock::GAME_DAYS_PASSED, 5.0),
    ] {
        forms.edids.insert(edid.to_ascii_lowercase(), id);
        forms.globals.insert(id, value);
    }
    let mut g = game(fnv_sim::World::new(
        Box::leak(Box::new(forms)),
        Box::leak(Box::new(fnv_sim::RefTable::default())),
        Default::default(),
    ));
    let (day, _) = crate::start_days(args.day, None, Some(5.0));
    let start = args.start_clock(args.hour.unwrap_or(12.0), day, 0.0);
    let mut residents = Residents::build(&empty_world_data(), &[], start, 80.0, true).unwrap();
    residents.core.prepare(&mut g, false);
    assert_eq!(
        (g.world.global(hour).unwrap(), g.world.global(days).unwrap()),
        (12.0, 5.0)
    );
}
