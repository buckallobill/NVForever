//! Joint progression's replay on a load (`super::replay_claims`,
//! coop-shared-progress.md §3.5) runs on the played world: what a replayed stage's script
//! does to the world stays. A synthetic plugin built in memory (no game data), its stage
//! script compiled from source by NVForever's compiler.

use super::*;
use crate::script_draw::tests::{play_over, record, sub, top};
use fnv_esm::raw::Subrecord;
use fnv_game::coop_joint::ClaimedStage;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::RefSlot;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::FormId;

const CELL: u32 = 0x200;
const GATE_REF: u32 = 0x300;
const GATE: u32 = 0x700;
const QUEST: u32 = 0x900;
const NAMES: [(&str, u32, &[u8; 4]); 2] = [("TGateRef", GATE_REF, b"REFR"), ("TReplayQuest", QUEST, b"QUST")];

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        NAMES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(editor_id)).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(n, _, _)| n.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}

/// SCHR, SCDA, SCRO and SCTX of a stage's result script compiled from `src`.
fn unit(table: &FunctionTable, src: &str) -> Vec<Subrecord> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    let mut schr = vec![0u8; 4];
    schr.extend((refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend(0u32.to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(1u16.to_le_bytes());
    let mut out = vec![sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone())];
    out.extend(refs.iter().map(|r| sub(b"SCRO", r.to_le_bytes().to_vec())));
    out.push(sub(b"SCTX", src.as_bytes().to_vec()));
    out
}

/// A game whose quest's stage 10 enables a reference placed initially disabled, with that
/// stage claimed in another player's world and not yet replayed.
fn world_with_a_claim() -> World {
    let functions = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let table = FunctionTable::load(&functions).unwrap();
    let mut quest = vec![sub(b"EDID", z("TReplayQuest")), sub(b"DATA", [vec![0u8; 4], 5.0f32.to_le_bytes().to_vec()].concat()), sub(b"INDX", 10i16.to_le_bytes().to_vec()), sub(b"QSDT", vec![0])];
    quest.extend(unit(&table, "TGateRef.Enable\n"));
    // Initially disabled (0x800), persistent (0x400).
    let gate = record(b"REFR", 0xC00, GATE_REF, &[sub(b"EDID", z("TGateRef")), sub(b"NAME", GATE.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = [record(b"CELL", 0, CELL, &[sub(b"EDID", z("TReplayCell")), sub(b"DATA", vec![0x01])]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &gate))].concat();
    let play = play_over(&[
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"ACTI", &record(b"ACTI", 0, GATE, &[sub(b"EDID", z("TGate"))])),
        top(b"QUST", &record(b"QUST", 0, QUEST, &quest)),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]);
    let mut scripts = ScriptState::over_plugins(play.lo.plugins);
    scripts.rt.as_mut().unwrap().game.player.claims.stages.entry(FormId(QUEST)).or_default().push(ClaimedStage { stage: 10, line: None });
    // The played world over the plugin's own references (`play_over`'s index is empty).
    let index = fnv_world::WorldIndex::build(play.lo, play.schema);
    let sim = SimState::new(play.lo, play.schema, &index);
    let mut world = World::new();
    world.insert_resource(play);
    world.insert_resource(sim);
    world.insert_resource(scripts);
    world
}

#[test]
fn a_replayed_stages_world_change_lands_in_the_played_world() {
    let mut world = world_with_a_claim();
    assert_eq!(world.resource::<SimState>().world.is_enabled(FormId(GATE_REF)), Ok(false), "placed initially disabled");
    replay_claims(&mut world);
    let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert!(game.quests.get(&FormId(QUEST)).is_some_and(|q| q.stages_done.contains(&10)), "the claimed stage is replayed");
    assert!(game.player.claims.stages.is_empty());
    assert_eq!(world.resource::<SimState>().world.is_enabled(FormId(GATE_REF)), Ok(true), "the stage's script enabled it in the played world");
}
