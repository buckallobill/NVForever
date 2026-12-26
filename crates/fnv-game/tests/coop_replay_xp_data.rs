//! Replay the claim sequence from #8804 against locally installed quest records.
//! The issue reports duplicate script XP after loading the character's own save.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_joint::ClaimedStage;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::Path;

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins = [Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Loaded { data, forms, refs }
}

fn quest(l: &Loaded, edid: &str) -> FormId {
    *l.data.quests.iter().find(|(_, d)| d.edid.as_deref() == Some(edid)).unwrap_or_else(|| panic!("{edid} is not in FalloutNV.esm")).0
}

/// The character's own world: the ledger waits in the character, as after a co-op session.
fn own_world<'a>(l: &'a Loaded, claims: &[(&str, i32)]) -> Game<'a> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    for (edid, stage) in claims {
        let q = quest(l, edid);
        g.player.claims.stages.entry(q).or_default().push(ClaimedStage { stage: *stage, line: None });
        g.player.claims.order.push(q);
    }
    g
}

/// Check each case independently, including the load and the first five gameplay frames.
fn assert_unpaid(l: &Loaded, claims: &[(&str, i32)]) {
    let mut g = own_world(l, claims);
    let before = g.player.xp;
    g.replay_claims();
    for (edid, stage) in claims {
        assert!(g.quest_state(quest(l, edid)).stages_done.contains(stage), "{edid} {stage} was not applied");
    }
    g.loading = true;
    g.frames(2);
    g.loading = false;
    g.frames(5);
    assert_eq!(g.player.xp, before, "replaying {claims:?} changed XP");
}

const LEDGER: [(&str, i32); 5] = [("VMQ01", 50), ("VMS20", 20), ("VMS20", 100), ("VMQ01", 100), ("VMQTops", 10)];

#[test]
fn replaying_a_ledger_pays_no_xp_on_the_load_or_the_first_frames() {
    let Some(dir) = nvf_test_data::data_dir() else {
        eprintln!("skipped: FNVLAB_DATA_DIR is not set");
        return;
    };
    let l = load(&dir);
    assert_unpaid(&l, &LEDGER);
    for claim in LEDGER {
        assert_unpaid(&l, &[claim]);
    }
}
