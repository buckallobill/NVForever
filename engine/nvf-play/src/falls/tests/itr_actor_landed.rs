use super::*;
use fnv_phys::{CharacterInput, CharacterParams, PhysParams, PhysWorld};

const NPC: FormId = FormId(0x801);
const EDGE: f32 = fnv_world::CELL_SIZE;
const HANDLER: &str = r#"SetEventHandler "ITR:OnActorLanded" (Begin Function {ref actor, float elapsed}
PrintC "%i|%.3f" actor elapsed
End)"#;

fn scene(listening: bool) -> App {
    let mut script = ScriptState::over_no_plugins();
    if listening {
        script.rt.as_mut().unwrap().game.run_source(HANDLER, Default::default()).unwrap();
    }
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(crate::sim::test_world::sim(vec![], vec![]))
        .init_resource::<Falls>()
        .add_message::<Fell>()
        .add_systems(Update, report_landings);
    app
}

fn terrain() -> PhysWorld {
    let mut world = PhysWorld::new(PhysParams::default());
    for (x, z) in [(0, 128.0), (1, 0.0)] {
        world.add_terrain((x, 0), &vec![z; fnv_world::land::SIDE.pow(2)]);
    }
    world
}

fn collect(app: &mut App, actor: FormId, jump: bool) -> (f32, Vec<String>, [f32; 3]) {
    let mut world = terrain();
    let mut character = world.add_character(actor.0, CharacterParams::default(), [EDGE - 64.0, 640.0, 128.0]);
    let mut ticks = 0;
    let mut duration = None;
    for i in 0..130 {
        let grounded = character.grounded;
        let start = character.feet[2];
        let input = CharacterInput { jump: jump && i == 10, velocity: if !jump && i >= 10 { [308.0, 0.0] } else { [0.0; 2] }, ..Default::default() };
        let s = world.move_character(&mut character, input);
        world.step();
        let fell = app.world_mut().resource_mut::<Falls>().step(character.id, start, &s, world.params.dt);
        if i >= 10 && !s.grounded {
            ticks += 1;
        }
        if let Some((height, air_time)) = fell.filter(|_| i >= 10) {
            assert!(!grounded && s.grounded);
            assert!(duration.replace(air_time).is_none());
            app.world_mut().write_message(Fell { actor, height, air_time, feet: s.feet });
        }
        app.update();
    }
    let expected = ticks as f32 * world.params.dt;
    assert!(expected > 0.1);
    assert!((duration.unwrap() - expected).abs() < 1e-5);
    let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    (expected, game.console_out.clone(), character.feet)
}

#[test]
fn itr_actor_landed_reports_jump_and_ledge_contacts_without_duplicate_ticks() {
    for (actor, jump) in [(FormId::PLAYER_REF, true), (NPC, false)] {
        let (elapsed, events, feet) = collect(&mut scene(true), actor, jump);
        assert_eq!(events, [format!("{:08X}|{elapsed:.3}", actor.0)]);
        let (silent_elapsed, silent_events, silent_feet) = collect(&mut scene(false), actor, jump);
        assert_eq!((silent_elapsed, silent_feet), (elapsed, feet));
        assert!(silent_events.is_empty());
    }
}

#[test]
fn itr_actor_landed_uses_a_fresh_interval_after_reload() {
    let mut app = scene(true);
    let mut world = terrain();
    let mut c = world.add_character(0, CharacterParams::default(), [640.0, 640.0, 320.0]);
    for _ in 0..5 {
        let start = c.feet[2];
        let result = world.move_character(&mut c, CharacterInput::default());
        assert!(!result.grounded);
        assert!(app.world_mut().resource_mut::<Falls>().step(c.id, start, &result, world.params.dt).is_none());
        world.step();
    }
    crate::save::restore_engine_for_test(app.world_mut());
    // Load at the same altitude, so a position discontinuity cannot mask stale time.
    let feet = c.feet;
    world.place_character(&mut c, feet);
    let mut steps = 0;
    loop {
        let start = c.feet[2];
        let s = world.move_character(&mut c, CharacterInput::default());
        let landed = app.world_mut().resource_mut::<Falls>().step(c.id, start, &s, world.params.dt);
        world.step();
        if let Some((height, air_time)) = landed {
            assert!((air_time - steps as f32 * world.params.dt).abs() < 1e-5);
            app.world_mut().write_message(Fell { actor: FormId::PLAYER_REF, height, air_time, feet: s.feet });
            break;
        }
        steps += 1;
        assert!(steps < 120);
    }
    app.update();
    let elapsed = steps as f32 * world.params.dt;
    assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.console_out,
        [format!("{:08X}|{elapsed:.3}", FormId::PLAYER_REF.0)]);
}
