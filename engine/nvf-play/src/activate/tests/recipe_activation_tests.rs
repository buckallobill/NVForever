use super::*;
use crate::script::{ScriptState, with_world};
use crate::script_draw::tests::{play_over, record, sub, top};
use fnv_script::vm::XVal;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use bevy::log::tracing_subscriber;
use bevy::log::tracing_subscriber::util::SubscriberInitExt;

const CATEGORY: FormId = FormId(0x810);

fn station() -> (App, FormId) {
    let text = |sig, value: &str| sub(sig, [value.as_bytes(), &[0]].concat());
    let source = b"scn TestStationScript\nstring_var source\nBegin OnActivate\nShowRecipeMenu TestStationRecipes\nEnd\n";
    let mut header = vec![0; 18];
    header.extend(1u16.to_le_bytes());
    let play = play_over(&[
        top(
            b"ACTI",
            &record(
                b"ACTI",
                0,
                0x800,
                &[
                    text(b"EDID", "TestStation"),
                    text(b"FULL", "Crafting Station"),
                    sub(b"SCRI", 0x820u32.to_le_bytes().to_vec()),
                ],
            ),
        ),
        top(
            b"SCPT",
            &record(
                b"SCPT",
                0,
                0x820,
                &[
                    text(b"EDID", "TestStationScript"),
                    sub(b"SCHR", header),
                    sub(b"SCDA", vec![]),
                    sub(b"SCTX", source.to_vec()),
                ],
            ),
        ),
        top(
            b"RCCT",
            &record(
                b"RCCT",
                0,
                CATEGORY.0,
                &[
                    text(b"EDID", "TestStationRecipes"),
                    text(b"FULL", "Station recipes"),
                ],
            ),
        ),
    ]);
    let mut app = scene(&[]);
    app.insert_resource(SimState::new(play.lo, play.schema, play.index));
    app.insert_resource(ScriptState::over_plugins(play.lo.plugins));
    app.insert_resource(play);
    app.init_resource::<ActivateNext>();
    app.edit_schedule(Update, |schedule| {
        schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
    });
    let XVal::Ref(id) = query(
        &mut app,
        r#"ref station = player.PlaceAtMe TestStation
SetModLocalData "test.station" station
SetFunctionValue station"#,
    ) else {
        panic!("script did not return the station reference");
    };
    assert_ne!(id, 0);
    (app, FormId(id))
}

fn query(app: &mut App, body: &str) -> XVal {
    app.world_mut()
        .resource_scope(|world, mut scripts: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            with_world(scripts.rt.as_mut().unwrap(), &mut sim, |rt| {
                rt.game
                    .run_query(&format!("Begin Function {{}}\n{body}\nEnd"), default())
                    .unwrap()
            })
        })
}

#[derive(Clone)]
struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn activation_log(app: &mut App, station: FormId) -> String {
    let output = LogWriter(Default::default());
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = subscriber.set_default();
    app.world_mut().resource_mut::<ActivateNext>().0 = Some(station.0);
    app.update();
    let bytes = std::mem::take(&mut *output.0.lock().unwrap());
    String::from_utf8(bytes).unwrap()
}

fn requests(app: &App) -> &[fnv_game::crafting::RecipeRequest] {
    &app.world()
        .resource::<ScriptState>()
        .rt
        .as_ref()
        .unwrap()
        .game
        .recipe_requests
}

#[test]
fn onactivate_opens_recipe_menu() {
    let (mut app, station) = station();
    let log = activation_log(&mut app, station);
    assert!(log.contains("its script's OnActivate ran"), "{log}");
    assert!(!log.contains("it cannot be activated"), "{log}");
    assert_eq!(requests(&app).len(), 1);
    assert_eq!(requests(&app)[0].category, CATEGORY);
    assert_eq!(requests(&app)[0].station, Some(station));
}

#[test]
fn preactivation_handler_can_replace_default_activation_with_recipe_menu() {
    let (mut app, station) = station();
    query(
        &mut app,
        r#"SetEventHandlerAlt "ShowOff:OnPreActivate" (Begin Function {ref actor, int allowed}
ref target = ThisAlt
target.ShowRecipeMenu TestStationRecipes
SetFunctionValue 0
End) 1::player"#,
    );
    let log = activation_log(&mut app, station);
    assert!(log.contains("a script requested the recipe menu"), "{log}");
    assert!(!log.contains("it cannot be activated"), "{log}");
    assert!(!log.contains("default action refused"), "{log}");
    assert_eq!(
        requests(&app).len(),
        1,
        "only the preactivation handler should open a menu"
    );
    assert_eq!(requests(&app)[0].category, CATEGORY);
}

#[test]
fn preactivation_veto_allows_a_later_scripted_activation_to_open_the_menu() {
    let (mut app, station) = station();
    query(
        &mut app,
        r#"SetEventHandlerAlt "ShowOff:OnPreActivate" (Begin Function {ref actor, int allowed}
SetFunctionValue 0
End) 1::player"#,
    );
    let log = activation_log(&mut app, station);
    assert!(
        log.contains("a pre-activation script intercepted the default action"),
        "{log}"
    );
    assert!(!log.contains("it cannot be activated"), "{log}");
    assert!(requests(&app).is_empty());
    query(
        &mut app,
        r#"ref station = GetModLocalData "test.station"
station.Activate player 1"#,
    );
    assert_eq!(requests(&app).len(), 1);
    assert_eq!(requests(&app)[0].category, CATEGORY);
}

#[test]
fn destroyed_station_still_refuses_activation_with_a_pending_recipe_menu() {
    let (mut app, station) = station();
    activation_log(&mut app, station);
    assert_eq!(requests(&app).len(), 1);
    query(
        &mut app,
        r#"ref station = GetModLocalData "test.station"
station.SetDestroyed 1"#,
    );
    let log = activation_log(&mut app, station);
    assert!(
        log.contains("destroyed or prevented, it cannot be activated"),
        "{log}"
    );
    assert_eq!(
        requests(&app).len(),
        1,
        "the destroyed station must leave the queue untouched"
    );
}

#[test]
fn destroyed_target_refusal_is_not_hidden_when_callback_queues_recipe() {
    let (mut app, station) = station();
    let XVal::Ref(other_id) = query(
        &mut app,
        r#"ref other = player.PlaceAtMe TestStation
SetModLocalData "test.other_station" other
SetFunctionValue other"#,
    ) else {
        panic!("script did not return the second station reference");
    };
    assert_ne!(other_id, 0);
    assert_ne!(other_id, station.0);
    query(
        &mut app,
        r#"SetEventHandlerAlt "ShowOff:OnPreActivate" (Begin Function {ref actor, int allowed}
ref target = ThisAlt
ref other = GetModLocalData "test.other_station"
other.ShowRecipeMenu TestStationRecipes
target.SetDestroyed 1
SetFunctionValue 1
End) 1::player"#,
    );
    let log = activation_log(&mut app, station);
    assert!(
        log.contains("destroyed or prevented, it cannot be activated"),
        "{log}"
    );
    assert!(
        log.contains("a script also queued a recipe menu request"),
        "{log}"
    );
    assert!(!log.contains("a script opened the recipe menu"), "{log}");
    assert_eq!(requests(&app).len(), 1);
    assert_eq!(requests(&app)[0].category, CATEGORY);
    assert_eq!(requests(&app)[0].station, Some(FormId(other_id)));
}
