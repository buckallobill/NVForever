//! What the master's own lines lend and take back in co-op (`fnv_game::coop_loans`, #10934).
//! The lines are found by their FormIDs in FalloutNV.esm.
//!
//! Needs the game data, which is never in the repository (`FNVLAB_DATA_DIR`,
//! docs/game-data-tests.md). Without it the tests print why they were skipped and pass.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_rewards::Outgoing;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::path::Path;

const MASTER: &str = "FalloutNV.esm";

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins = vec![Plugin::open(dir.join(MASTER)).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Loaded { data, forms, refs }
}

fn game(l: &Loaded, guest: bool) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = guest;
    g.coop_rewards.on = !guest;
    g
}

/// The host says `line`.
fn say(g: &mut Game, line: u32, end: bool) {
    let def = &g.data.infos[&FormId(line)];
    let unit = if end { def.end } else { def.begin }.expect("the line has the script");
    g.run_result(unit, RunCtx { self_ref: Some(FormId::PLAYER_REF), action_ref: None, quest: def.quest });
}

fn hear(host: &mut Game, guest: &mut Game) {
    let mut last = None;
    for o in host.coop_rewards.outgoing() {
        match o {
            // Every item, unique or not: whom a unique reward goes to is not the matter here.
            Outgoing::Gift(gift) => {
                if let Some(q) = gift.quest {
                    guest.player.claims.stages.entry(q).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 0, line: None });
                }
                guest.take_coop_gift(&gift, &mut last).unwrap();
            }
            Outgoing::Loan(l) => {
                guest.coop_take_back(l.id, l.loan).unwrap();
            }
        }
    }
}

fn form(l: &Loaded, edid: &str) -> FormId {
    l.data.by_edid(edid).unwrap_or_else(|| panic!("no {edid}"))
}

fn carried(g: &Game, item: FormId) -> i32 {
    g.world.peek(FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()).map_or(0, |i| i.count(item))
}

#[test]
fn the_silver_rush_guards_gear_goes_back_from_every_player() {
    let Some(dir) = nvf_test_data::data_dir_with(&[MASTER]) else { return };
    let l = load(&dir);
    let (mut host, mut guest) = (game(&l, false), game(&l, true));
    let (armour, rifle, cells) = (form(&l, "VFSArmorCombatBlackVanGraff"), form(&l, "VFSWeapPlasmaRifleVanGraff"), form(&l, "AmmoMicroFusionCell"));
    let gear = [armour, rifle, cells];
    say(&mut host, 0x0012_51B3, false);
    say(&mut host, 0x0012_51A1, false);
    hear(&mut host, &mut guest);
    for g in [&host, &guest] {
        assert_eq!(gear.map(|i| carried(g, i)), [1, 1, 100]);
    }
    guest.world.equip(FormId::PLAYER_REF, armour).unwrap();
    say(&mut host, 0x0012_519B, true);
    hear(&mut host, &mut guest);
    for g in [&host, &guest] {
        assert_eq!(gear.map(|i| carried(g, i)), [0, 0, 100]);
    }
}
