//! The quest weapons, supplies and quest panels a co-op guest's game finds in FalloutNV.esm
//! (`fnv_game::coop_quest_tools`, `fnv_game::coop_party_menu`, #10012): HELIOS One's are among
//! them, and the scan keeps to what it is for. So it does for the quests that make a held item
//! work, in two add-ons.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// [observed: FalloutNV.esm] The quest of HELIOS One, its ammunition, the quest its weapon
/// starts, and the Reflector Control Panel's reference.
const HELIOS: FormId = FormId(0x000E_282D);
const CHARGE: FormId = FormId(0x0016_AEF9);
const PROCEDURE: FormId = FormId(0x0016_AEFF);
const PANEL_REF: FormId = FormId(0x000E_07DF);
/// The explosion of the weapon's strike.
const STRIKE: FormId = FormId(0x0017_2FBD);
/// Vault 3's panel, which activates a door: its use stays the guest's own.
const VAULT_PANEL_REF: FormId = FormId(0x0017_6AAE);

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path, names: &[&str]) -> Loaded {
    let plugins: Vec<Plugin> = names.iter().map(|n| Plugin::open(dir.join(n)).unwrap()).collect();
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

/// [observed: `fnvtool script decode --all`] The quests of Lonesome Road's auto-inject
/// stimpaks and Snakebit Tourniquet (second in this load order) and of the Classic Pack's
/// canteen, whose records have the game's own index.
#[test]
fn the_canteens_and_the_auto_inject_items_quests_are_found_and_no_other() {
    let Some(dir) = data_dir() else { return };
    let names = ["FalloutNV.esm", "LonesomeRoad.esm", "ClassicPack.esm"];
    if let Some(missing) = names.iter().find(|n| !dir.join(n).is_file()) {
        eprintln!("skipped: no {missing}");
        return;
    }
    let l = load(&dir, &names);
    assert_eq!(l.data.quest_tools().item_quests.iter().copied().collect::<Vec<_>>(), [FormId(0x0017_4095), FormId(0x0100_CDCE)]);
}

#[test]
fn helios_ones_weapon_supply_and_panel_are_found() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir, &["FalloutNV.esm"]);
    let t = l.data.quest_tools();
    eprintln!("procedures {:?}, scripts {:?}, blasts {:?}", t.procedures, t.scripts, t.blasts);
    for s in &t.supplies {
        eprintln!("supply of {} ({}): {:?}", s.quest, l.data.name(s.quest), s.items);
    }
    assert!(t.procedures.contains(&PROCEDURE) && t.blasts.contains(&STRIKE));
    assert!(t.supplies.iter().any(|s| s.quest == HELIOS && s.items.contains(&CHARGE)));

    let mut g = fnv_extender::new_game(&l.data, World::new(&l.forms, &l.refs, SimConfig::default()), GameConfig::default());
    g.story_plugins = vec![0];
    assert!(g.party_quest_object(PANEL_REF));
    assert!(!g.party_quest_object(VAULT_PANEL_REF));
    let mut routed = std::collections::BTreeMap::<String, Vec<FormId>>::new();
    for (&id, p) in l.refs.iter() {
        if g.party_quest_object(id) {
            routed.entry(format!("{} {} {}", l.data.form_script[&p.base], String::from_utf8_lossy(&l.data.sig(p.base).unwrap_or(*b"????")), l.data.name(p.base))).or_default().push(id);
        }
    }
    eprintln!("{} kinds of object that move a quest", routed.len());
    for (name, refs) in &routed {
        eprintln!("  {name}: {refs:?}");
    }
    let _: &Game = &g;
}
