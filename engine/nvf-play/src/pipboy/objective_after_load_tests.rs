//! `DataState::restore_active_quest`, which a loaded save runs (#1610), also gives the game's
//! current objective when the save does not keep it (a save from before #9930). Made-up
//! plugin, no game data.

use super::data::DataState;
use crate::script::ScriptState;
use bevy::prelude::World;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_sim::FormId;

const QUEST: u32 = 0x901;

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

fn record(sig: &[u8; 4], fid: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    [&sig[..], &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
}

fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), sig, &0i32.to_le_bytes(), &[0; 8], body].concat()
}

fn state() -> ScriptState {
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let quest = record(
        b"QUST",
        QUEST,
        &[
            sub(b"EDID", z("LoadObjQuest")),
            sub(b"DATA", vec![0u8; 8]),
            sub(b"QOBJ", 30i32.to_le_bytes().to_vec()),
            sub(b"NNAM", z("Obj 30")),
            sub(b"QOBJ", 10i32.to_le_bytes().to_vec()),
            sub(b"NNAM", z("Obj 10")),
        ],
    );
    let bytes = [record(b"TES4", 0, &[sub(b"HEDR", hedr)]), top(b"QUST", &quest)].concat();
    ScriptState::over_plugins(&[fnv_esm::Plugin::parse(&bytes, "LoadObj.esm".into()).unwrap()])
}

/// A save is loaded: its objectives are back, the current objective (not in the save) is not,
/// and the active quest is restored last. After it the function must not answer 0 while an
/// objective of the active quest is open (as on `main`: its lowest open one).
#[test]
fn a_loaded_save_has_the_active_quests_lowest_open_objective_as_the_current_one() {
    let mut world = World::new();
    let mut state = state();
    {
        let game = &mut state.rt.as_mut().unwrap().game;
        let q = FormId(QUEST);
        game.set_objective(q, 30, Some(true), None);
        game.set_objective(q, 10, Some(true), None);
        // what a load gives: the objectives are restored, the current objective is not
        game.other.last_current_objective = 0;
    }
    world.insert_resource(state);

    DataState::restore_active_quest(&mut world, QUEST);

    let rt = world.resource::<ScriptState>().rt.as_ref().unwrap();
    assert_eq!(rt.game.ui.active_quest, Some(FormId(QUEST)));
    assert_eq!(rt.game.other.last_current_objective, 10);
}
/// #9930: a save that kept the answer (`GameSnapshot::current_objective`) keeps it through
/// the active quest's restore, though it is not the lowest open objective.
#[test]
fn a_loaded_save_that_kept_the_current_objective_keeps_it() {
    let mut world = World::new();
    let mut state = state();
    {
        let game = &mut state.rt.as_mut().unwrap().game;
        let q = FormId(QUEST);
        game.set_objective(q, 10, Some(true), None);
        game.set_objective(q, 30, Some(true), None);
        // what `Game::restore` gives for a save with the answer
        game.other.last_current_objective = 30;
        game.other.current_objective_saved = true;
    }
    world.insert_resource(state);

    DataState::restore_active_quest(&mut world, QUEST);

    let rt = world.resource::<ScriptState>().rt.as_ref().unwrap();
    assert_eq!(rt.game.other.last_current_objective, 30);
}
