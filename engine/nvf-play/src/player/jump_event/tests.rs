use super::*;
use crate::phys::{cells::PhysCell, LoadedCell, PhysState};
use crate::player::{step, Lunge, MoveIntent, MoveSpeeds, NoClip, Player, Status};
use crate::PlayState;
use std::time::Duration;

const NPC: FormId = FormId(0x801);
const EDGE: f32 = fnv_world::CELL_SIZE;
const HANDLER: &str = r#"SetEventHandler "ITR:OnJumpStart" (Begin Function {ref actor}
PrintC "%i" actor
End)"#;

fn scene(listening: bool) -> App {
    let mut phys = PhysState::default();
    for (x, z) in [(0, 128.0), (1, 0.0)] {
        phys.cells.insert(PhysCell::Exterior(x, 0), LoadedCell { refs: Vec::new(), surface: None });
        phys.world.add_terrain((x, 0), &vec![z; fnv_world::land::SIDE.pow(2)]);
    }
    let feet = phys.arrive_player([EDGE - 64.0, 640.0, 128.0]).feet;
    assert!(phys.player.as_ref().unwrap().grounded);
    assert!(phys.add_npc(NPC.0, [EDGE - 200.0, 800.0, 128.0]));
    let mut script = ScriptState::over_no_plugins();
    if listening {
        script.rt.as_mut().unwrap().game.run_source(HANDLER, Default::default()).unwrap();
    }
    let player = Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet, body_eye: None, body_view: None, placed: None };
    let mut app = App::new();
    app.insert_resource(State::new(PlayState::Playing))
        .insert_resource(crate::script_draw::tests::play_over(&[]))
        .insert_resource(MoveSpeeds { walk: 77.0, run: 308.0 })
        .insert_resource(player)
        .insert_resource(phys)
        .insert_resource(script)
        .insert_resource(crate::sim::test_world::sim(vec![], vec![]))
        .init_resource::<Time>()
        .init_resource::<MoveIntent>()
        .init_resource::<Status>()
        .init_resource::<crate::furniture::PlayerSeat>()
        .init_resource::<NoClip>()
        .init_resource::<Lunge>()
        .init_resource::<crate::inertia::MovementInertia>()
        .add_message::<crate::rumble::Landed>()
        .add_message::<crate::falls::Fell>()
        .add_message::<JumpStarted>()
        .add_systems(Update, (step, dispatch).chain());
    for _ in 0..10 {
        tick(&mut app);
    }
    app
}

fn tick(app: &mut App) {
    let dt = app.world().resource::<PhysState>().world.params.dt;
    app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(dt));
    app.update();
}

fn player(app: &App) -> &fnv_phys::Character {
    app.world().resource::<PhysState>().player.as_ref().unwrap()
}

fn console(app: &App) -> &[String] {
    &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.console_out
}

#[test]
fn itr_jump_start_reports_player_and_npc_impulses_once_with_physics_parity() {
    let mut listening = scene(true);
    let mut silent = scene(false);
    for i in 0..75 {
        for app in [&mut listening, &mut silent] {
            // A second request while airborne supplies no second impulse.
            if i == 0 || i == 3 {
                app.world_mut().resource_mut::<MoveIntent>().jump = true;
                app.world_mut().resource_mut::<PhysState>().npcs.get_mut(&NPC.0).unwrap().jump = true;
            }
            tick(app);
        }
        assert_eq!(player(&listening).feet, player(&silent).feet);
        assert_eq!(player(&listening).vertical_speed, player(&silent).vertical_speed);
        assert_eq!(player(&listening).grounded, player(&silent).grounded);
    }
    assert_eq!(console(&listening), ["00000014", "00000801"]);
    assert!(console(&silent).is_empty());
    assert!(silent.world().resource::<Messages<JumpStarted>>().is_empty());
}

#[test]
fn itr_jump_start_ledge_and_reload_do_not_supply_a_jump_impulse() {
    let mut app = scene(true);
    app.world_mut().resource_mut::<MoveIntent>().right = 1.0;
    let mut was_airborne = false;
    for _ in 0..85 {
        tick(&mut app);
        was_airborne |= !player(&app).grounded;
    }
    assert!(was_airborne && player(&app).grounded && player(&app).feet[2] < 32.0);
    assert!(console(&app).is_empty());

    app.world_mut().resource_mut::<MoveIntent>().right = 0.0;
    app.world_mut().resource_mut::<MoveIntent>().jump = true;
    tick(&mut app);
    assert_eq!(console(&app), ["00000014"]);

    app.world_mut().resource_scope(|world, mut sim: Mut<SimState>| {
        let mut scripts = world.resource_mut::<ScriptState>();
        let rt = scripts.rt.as_mut().unwrap();
        let saved = with_world(rt, &mut sim, |rt| rt.game.snapshot());
        rt.restore_save(&mut sim, saved).unwrap();
        rt.game.run_source(HANDLER, Default::default()).unwrap();
    });
    tick(&mut app);
    assert!(console(&app).is_empty(), "loading cannot replay a consumed jump");
}
