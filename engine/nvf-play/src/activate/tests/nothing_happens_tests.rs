//! "Nothing happens" is said only when nothing did (#10266): E on switches of our own
//! making that set another reference off, play a sound or a sequence, or do nothing.
use super::crosshair_water_tests::{group, rec};
use super::*;
use crate::script::{ScriptState, with_world};
use crate::script_draw::tests::play_over;
use crate::world_sounds::{SoundForms, WorldSounds};
use fnv_extender::nvse_jip14::NvseJip14Game;

const SWITCH: u32 = 0x910;
/// An activator with an activation sound (VNAM).
const BUZZER: u32 = 0x911;
const SOUND: u32 = 0x912;
const LAMP: u32 = 0x913;
const CELL: u32 = 0x930;
/// Sets `LAMP_REF` off a second later.
const PARENT_REF: u32 = 0x920;
const LAMP_REF: u32 = 0x921;
const PLAIN_REF: u32 = 0x922;
const BUZZER_REF: u32 = 0x923;

/// The player facing `target`.
fn facing(target: u32) -> App {
    let text = |s: &str| [s.as_bytes(), &[0]].concat();
    let placed = |id: u32, base: u32, more: &[([u8; 4], Vec<u8>)]| {
        let mut fields = vec![(*b"NAME", base.to_le_bytes().to_vec())];
        fields.extend_from_slice(more);
        fields.push((*b"DATA", vec![0; 24]));
        rec(*b"REFR", id, &fields)
    };
    let acti = |id: u32, name: &str, more: &[([u8; 4], Vec<u8>)]| {
        let mut fields = vec![(*b"EDID", text(&name.replace(' ', ""))), (*b"FULL", text(name))];
        fields.extend_from_slice(more);
        rec(*b"ACTI", id, &fields)
    };
    // XAPR: the parent, then the delay in seconds [documented: traps.md §2].
    let parent = [PARENT_REF.to_le_bytes(), 1f32.to_le_bytes()].concat();
    let refs = [placed(PARENT_REF, SWITCH, &[]), placed(LAMP_REF, LAMP, &[(*b"XAPR", parent)]), placed(PLAIN_REF, SWITCH, &[]), placed(BUZZER_REF, BUZZER, &[])].concat();
    let cell = [rec(*b"CELL", CELL, &[(*b"DATA", vec![1])]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    let actis = [acti(SWITCH, "Test Switch", &[]), acti(BUZZER, "Test Buzzer", &[(*b"VNAM", SOUND.to_le_bytes().to_vec())]), acti(LAMP, "Test Lamp", &[])].concat();
    let mut play = play_over(&[
        group(*b"SOUN", 0, &rec(*b"SOUN", SOUND, &[(*b"EDID", text("TestBuzz"))])),
        group(*b"ACTI", 0, &actis),
        group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]);
    play.0.index = Box::leak(Box::new(WorldIndex::build(play.lo, play.schema)));
    let mut app = scene(&[(target, 60.0)]);
    app.insert_resource(SimState::new(play.lo, play.schema, play.index));
    app.insert_resource(ScriptState::over_plugins(play.lo.plugins));
    app.insert_resource(WorldSounds::with_forms(SoundForms::build(play.lo)));
    app.insert_resource(play);
    app.update();
    assert_eq!(app.world().resource::<Target>().0.as_ref().map(|t| t.form_id), Some(target));
    app
}

/// The line on screen after E.
fn said(app: &mut App) -> String {
    press_e(app);
    assert_eq!(drain::<crate::world_sounds::Activated>(app).len(), 1, "it was activated");
    app.world().resource::<HudMessage>().text.clone()
}

/// The player report: a switch without a script that opens a hatch a second later.
#[test]
fn a_switch_that_sets_something_off_does_not_say_nothing_happens() {
    let mut app = facing(PARENT_REF);
    assert_eq!(said(&mut app), "");
    let scripts = app.world().resource::<ScriptState>();
    let due: Vec<FormId> = scripts.rt.as_ref().unwrap().game.due_children.iter().map(|d| d.child).collect();
    assert_eq!(due, [FormId(LAMP_REF)]);
}

/// What it would set off is gone: nothing happens, and it says so.
#[test]
fn a_switch_whose_child_is_disabled_says_nothing_happens() {
    let mut app = facing(PARENT_REF);
    app.world_mut().resource_mut::<SimState>().world.set_enabled(FormId(LAMP_REF), false).unwrap();
    assert_eq!(said(&mut app), "Test Switch: nothing happens");
}

#[test]
fn a_switch_that_does_nothing_still_says_so() {
    assert_eq!(said(&mut facing(PLAIN_REF)), "Test Switch: nothing happens");
}

#[test]
fn an_activator_with_a_sound_of_its_own_does_not_say_nothing_happens() {
    assert_eq!(said(&mut facing(BUZZER_REF)), "");
}

/// Its model's "Open", then "Close"; a model with neither plays nothing.
#[test]
fn an_activator_that_plays_its_sequence_does_not_say_nothing_happens() {
    let with = |names: &[&str]| {
        let mut app = facing(PLAIN_REF);
        let names = names.iter().map(|n| n.to_string()).collect();
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.set_sequences(FormId(PLAIN_REF), Some(names));
        app
    };
    let mut app = with(&["Open", "Close"]);
    assert_eq!((said(&mut app), said(&mut app)), (String::new(), String::new()));
    assert_eq!(said(&mut with(&["Forward"])), "Test Switch: nothing happens");
    // It opens and has no way back: the second press moves nothing.
    let mut app = with(&["Open"]);
    assert_eq!((said(&mut app).as_str(), said(&mut app).as_str()), ("", "Test Switch: nothing happens"));
}

/// The same rule for an activation by a script or a test aid, shown from its event.
#[test]
fn a_scripts_activation_goes_by_the_same_rule() {
    let lines = |target: u32| {
        let mut app = facing(target);
        app.world_mut().resource_scope(|world, mut scripts: Mut<ScriptState>| {
            let index = world.resource::<PlayWorld>().index;
            let mut sim = world.resource_mut::<SimState>();
            let rt = scripts.rt.as_mut().unwrap();
            let from = rt.game.events.len();
            with_world(rt, &mut sim, |rt| rt.activate_as_player(FormId(target)).unwrap());
            rt.lines_since(from, &sim, index)
        })
    };
    assert_eq!(lines(PARENT_REF), Vec::<String>::new());
    assert_eq!(lines(PLAIN_REF), ["Test Switch: nothing happens"]);
}
