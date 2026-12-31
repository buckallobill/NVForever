//! Scripts without a plugin that react to the player's Activate on a reference with no
//! script of its own: water, a lock, a static (#9280, #9253, #9220). The scripts are our own.
use super::crosshair_water_tests::{group, rec};
use super::*;
use crate::script::{ScriptState, with_world};
use crate::script_draw::tests::play_over;
use fnv_script::vm::XVal;

const DRINK: u32 = 0x910;
const WATER: u32 = 0x911;
const SINK: u32 = 0x912;
const SINK_REF: u32 = 0x922;
const BOX: u32 = 0x913;
const BOX_REF: u32 = 0x923;
const BARREL: u32 = 0x914;
const BARREL_REF: u32 = 0x924;
const CELL: u32 = 0x930;
const AIM: u8 = 6;

/// The player facing `target`: a sink that gives water, a locked box or a static barrel.
fn facing(target: u32) -> App {
    let text = |s: &str| [s.as_bytes(), &[0]].concat();
    let placed = |id: u32, base: u32, more: &[([u8; 4], Vec<u8>)]| {
        let mut fields = vec![(*b"NAME", base.to_le_bytes().to_vec())];
        fields.extend_from_slice(more);
        fields.push((*b"DATA", vec![0; 24]));
        rec(*b"REFR", id, &fields)
    };
    // XLOC: the level, then no key [documented: cells-refs.md].
    let lock = [vec![25, 0, 0, 0], vec![0; 16]].concat();
    let refs = [placed(SINK_REF, SINK, &[]), placed(BOX_REF, BOX, &[(*b"XLOC", lock)]), placed(BARREL_REF, BARREL, &[])].concat();
    let cell = [rec(*b"CELL", CELL, &[(*b"DATA", vec![1])]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    let mut play = play_over(&[
        group(*b"SPEL", 0, &rec(*b"SPEL", DRINK, &[(*b"EDID", text("TestDrink")), (*b"SPIT", vec![0; 16])])),
        group(*b"WATR", 0, &rec(*b"WATR", WATER, &[(*b"EDID", text("TestWater")), (*b"XNAM", DRINK.to_le_bytes().to_vec())])),
        group(*b"ACTI", 0, &rec(*b"ACTI", SINK, &[(*b"EDID", text("TestSink")), (*b"FULL", text("Test Sink")), (*b"WNAM", WATER.to_le_bytes().to_vec())])),
        group(*b"CONT", 0, &rec(*b"CONT", BOX, &[(*b"EDID", text("TestBox")), (*b"FULL", text("Test Box")), (*b"DATA", vec![0; 5])])),
        group(*b"STAT", 0, &rec(*b"STAT", BARREL, &[(*b"EDID", text("TestBarrel"))])),
        group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]);
    play.0.index = Box::leak(Box::new(WorldIndex::build(play.lo, play.schema)));
    let mut app = scene(&[(target, 60.0)]);
    app.init_resource::<Time>();
    app.insert_resource(SimState::new(play.lo, play.schema, play.index));
    app.insert_resource(ScriptState::over_plugins(play.lo.plugins));
    app.insert_resource(play);
    app
}

fn query(app: &mut App, body: &str) -> XVal {
    app.world_mut().resource_scope(|world, mut scripts: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(scripts.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), default()).unwrap())
    })
}

fn count(app: &mut App) -> f64 {
    match query(app, "SetFunctionValue (GetModLocalData \"test.count\")") {
        XVal::Num(n) => n,
        v => panic!("not a number: {v:?}"),
    }
}

fn aim(app: &mut App, held: bool) {
    let mut scripts = app.world_mut().resource_mut::<ScriptState>();
    scripts.rt.as_mut().unwrap().game.input.pad_controls = u32::from(held) << AIM;
}

/// Seconds pass with Activate as it is.
fn wait(app: &mut App, seconds: f32) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(seconds));
    app.update();
}

fn drinks(app: &mut App) -> usize {
    drain::<crate::world_sounds::Activated>(app).len()
}

/// #9280: a handler that takes the drink's place while Aim is held on the controller runs
/// once a press, however long Activate stays down; with Aim up the sink is drunk from.
#[test]
fn a_handler_takes_the_sinks_drink_while_aim_is_held_on_the_controller() {
    let mut app = facing(SINK_REF);
    app.update();
    let t = app.world().resource::<Target>().0.clone().expect("the sink is the target");
    assert_eq!((t.form_id, &t.action), (SINK_REF, &Action::Drink));
    query(&mut app, r#"SetModLocalData "test.count" 0
SetEventHandlerAlt "ShowOff:OnPreActivate" (Begin Function {ref actor, int allowed}
if IsControlPressed 6
SetModLocalData "test.count" ((GetModLocalData "test.count") + 1)
SetFunctionValue 0
endif
End) 1::player"#);

    aim(&mut app, true);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
    app.update();
    assert_eq!((count(&mut app), drinks(&mut app)), (1.0, 0), "the script's, not a drink");
    for _ in 0..3 {
        wait(&mut app, SIP_SECONDS + 0.1);
    }
    assert_eq!((count(&mut app), drinks(&mut app)), (1.0, 0), "once a press");

    // Aim up: the sink is drunk from, again and again while held (#5896).
    aim(&mut app, false);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::KeyE);
    wait(&mut app, 0.1);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
    app.update();
    wait(&mut app, SIP_SECONDS + 0.1);
    assert_eq!((count(&mut app), drinks(&mut app)), (1.0, 2));
}

/// The player's movement held as by the drinking animation, or free; the crosshair on the
/// sink or off it.
fn drinking(app: &mut App, held: bool, on_water: bool) {
    app.world_mut().resource_mut::<crate::control::ControlLocks>().movement = held;
    app.world_mut().resource_mut::<Player>().heading = if on_water { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 };
}

/// #10229: Activate held on while the drinking animation takes the crosshair off the sink
/// drinks again when the sink is the target and the player free; let go meanwhile, or off
/// the sink with the player free, it does not.
#[test]
fn a_held_activate_drinks_on_after_the_animation_took_the_crosshair_away() {
    let run = |let_go: bool, away_when_free: bool| {
        let mut app = facing(SINK_REF);
        app.init_resource::<crate::control::ControlLocks>();
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
        app.update();
        assert_eq!(drinks(&mut app), 1);
        drinking(&mut app, true, false);
        wait(&mut app, 1.0);
        wait(&mut app, 0.5);
        assert_eq!(target(&app), None, "off the sink");
        if let_go {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::KeyE);
            wait(&mut app, 0.1);
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
            app.update();
        }
        if away_when_free {
            drinking(&mut app, false, false);
            wait(&mut app, 0.1);
            wait(&mut app, 0.1);
        }
        drinking(&mut app, !away_when_free, true);
        wait(&mut app, 0.5);
        wait(&mut app, 0.1);
        drinking(&mut app, false, true);
        wait(&mut app, 0.5);
        drinks(&mut app)
    };
    assert_eq!(run(false, false), 1, "held on: a second drink");
    assert_eq!(run(true, false), 0, "let go during the animation");
    assert_eq!(run(false, true), 0, "looked away once free");
}

/// #9253: on a lock without its key a handler hears the activation first and can keep the
/// lockpicking menu (or its refusal) from coming; one that only looks on does not.
#[test]
fn a_handler_hears_a_locked_box_and_can_take_the_place_of_lockpicking() {
    let mut app = facing(BOX_REF);
    app.update();
    let t = app.world().resource::<Target>().0.clone().expect("the box is the target");
    assert!(matches!(t.action, Action::Locked { .. }), "{:?}", t.action);
    query(&mut app, r#"SetModLocalData "test.count" 0
SetModLocalData "test.take" 0
SetEventHandlerAlt "ShowOff:OnPreActivate" (Begin Function {ref actor, int allowed}
ref target = ThisAlt
SetModLocalData "test.count" (target.GetLockLevel)
if GetModLocalData "test.take"
target.Unlock
SetFunctionValue 0
endif
End) 1::player"#);
    press_e(&mut app);
    assert_eq!(count(&mut app), 25.0, "the lock's level");
    assert_eq!(drain::<crate::lockpick::OpenLockpick>(&mut app).len(), 1, "looked on only");
    query(&mut app, "SetModLocalData \"test.take\" 1");
    press_e(&mut app);
    assert!(drain::<crate::lockpick::OpenLockpick>(&mut app).is_empty());
    press_e(&mut app);
    assert_eq!(drain::<OpenContainer>(&mut app).len(), 0, "the handler still takes it");
    query(&mut app, "SetModLocalData \"test.take\" 0");
    press_e(&mut app);
    assert_eq!(drain::<OpenContainer>(&mut app).len(), 1, "unlocked by the script, it opens");
}

/// #9220: a static is no activation target, but a script polling the crosshair and Activate
/// on the controller has both.
#[test]
fn a_script_polls_a_static_under_the_crosshair_and_activate_on_the_controller() {
    let mut app = facing(BARREL_REF);
    app.update();
    assert_eq!(target(&app), None);
    let polled = "SetFunctionValue (IsControlPressed 5 && GetCrosshairRef == TestBarrelRef)".replace("TestBarrelRef", &format!("0x{BARREL_REF:X}"));
    assert_eq!(query(&mut app, &polled), XVal::Num(0.0));
    app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.input.pad_controls = 1 << 5;
    assert_eq!(query(&mut app, &polled), XVal::Num(1.0));
}

/// The one-line handler the smoke scenario `drink-script-takes-it` registers in the console.
#[test]
fn an_expression_handler_refuses_the_drink_while_aim_is_held() {
    let mut app = facing(SINK_REF);
    app.update();
    query(&mut app, r#"SetEventHandlerAlt "ShowOff:OnPreActivate" ({ref a, int n} => IsControlPressed 6 == 0)"#);
    aim(&mut app, true);
    press_e(&mut app);
    assert_eq!(drinks(&mut app), 0);
    aim(&mut app, false);
    press_e(&mut app);
    assert_eq!(drinks(&mut app), 1);
}

const TRUNK: u32 = 0x915;
const TRUNK_REF: u32 = 0x925;
const LOOT: [u32; 2] = [0x916, 0x917];

/// The player facing a trunk that holds one of each of [`LOOT`], with Quick Loot's systems
/// where the game has them.
fn facing_the_trunk() -> App {
    let text = |s: &str| [s.as_bytes(), &[0]].concat();
    let entry = |item: u32| (*b"CNTO", [item.to_le_bytes(), 1i32.to_le_bytes()].concat());
    let misc = |id: u32, name: &str| rec(*b"MISC", id, &[(*b"EDID", text(name)), (*b"FULL", text(name)), (*b"DATA", vec![0; 8])]);
    let placed = rec(*b"REFR", TRUNK_REF, &[(*b"NAME", TRUNK.to_le_bytes().to_vec()), (*b"DATA", vec![0; 24])]);
    let cell = [rec(*b"CELL", CELL, &[(*b"DATA", vec![1])]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &placed))].concat();
    let mut play = play_over(&[
        // The player, whose inventory the list's other side is.
        group(*b"NPC_", 0, &rec(*b"NPC_", FormId::PLAYER_BASE.0, &[(*b"EDID", text("Player"))])),
        group(*b"MISC", 0, &[misc(LOOT[0], "TestCup"), misc(LOOT[1], "TestPlate")].concat()),
        group(*b"CONT", 0, &rec(*b"CONT", TRUNK, &[(*b"EDID", text("TestTrunk")), (*b"FULL", text("Test Trunk")), entry(LOOT[0]), entry(LOOT[1]), (*b"DATA", vec![0; 5])])),
        group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]);
    play.0.index = Box::leak(Box::new(WorldIndex::build(play.lo, play.schema)));
    let mut app = scene(&[(TRUNK_REF, 60.0)]);
    app.init_resource::<Time>()
        .init_resource::<crate::quick_loot::QuickLoot>()
        .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
        .add_message::<crate::crime::ItemsTaken>()
        .add_systems(Update, crate::quick_loot::follow.after(find_target).before(activate));
    app.insert_resource(SimState::new(play.lo, play.schema, play.index));
    app.insert_resource(ScriptState::over_plugins(play.lo.plugins));
    app.insert_resource(play);
    app
}

/// #10963: Quick Loot with Activate on another key: a press takes a stack and asks for no
/// menu, that frame, while held or as the key comes up; only the next press, on what is
/// now empty, opens it. In a process of its own: Quick Loot's switch and its hold on the
/// keys are one for the whole process.
#[test]
fn a_rebound_activate_takes_from_the_quick_loot_list_and_opens_no_menu() {
    const CHILD: &str = "NVF_QUICK_LOOT_REBOUND_CHILD";
    const TEST: &str = "activate::tests::handler_activation_tests::a_rebound_activate_takes_from_the_quick_loot_list_and_opens_no_menu";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", TEST, "--nocapture"]).env(CHILD, "1").output().unwrap();
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && stdout.contains("1 passed"), "{stdout}\n{stderr}");
        return;
    }
    crate::quick_loot::switch_on_for_tests();
    for key in [KeyCode::KeyE, KeyCode::KeyF] {
        let mut app = facing_the_trunk();
        app.world_mut().resource_mut::<crate::bindings::Bindings>().rebind(crate::bindings::Control::Activate, crate::bindings::Input::Key(key));
        wait(&mut app, 0.1);
        wait(&mut app, 0.1);
        assert!(crate::quick_loot::holds_input(), "{key:?}: the list shows");
        let has = |app: &mut App| LOOT.map(|i| app.world_mut().resource_mut::<SimState>().world.item_count(FormId::PLAYER_REF, FormId(i)).unwrap()).iter().sum::<i32>();
        // The menus asked for, counted every frame: a message is kept for two only.
        let tap = |app: &mut App| {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.update();
            let mut asked = drain::<OpenContainer>(app).len();
            for held in [Some(0.1), Some(1.0), None, Some(0.1)] {
                if let Some(seconds) = held {
                    wait(app, seconds);
                } else {
                    // The key comes up: its edge is there for this frame.
                    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(key);
                    app.update();
                }
                asked += drain::<OpenContainer>(app).len();
            }
            asked
        };
        for taken in 1..=2 {
            assert_eq!(tap(&mut app), 0, "{key:?}: press {taken} opens nothing");
            assert_eq!(has(&mut app), taken, "{key:?}: and takes one");
        }
        assert_eq!(tap(&mut app), 1, "{key:?}: the press on the emptied trunk opens the menu");
    }
}
