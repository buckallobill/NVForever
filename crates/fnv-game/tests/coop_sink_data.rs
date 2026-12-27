//! A co-op guest uses the Sink's Central Intelligence Unit and a light switch the host has
//! unlocked (#9917), over FalloutNV.esm's and OldWorldBlues.esm's own records:
//! - the unit (reference 0x0100E6F7, SCPT 0x0100F075) and the first light switch (reference
//!   0x0100C8C3, SCPT 0x0100F073) keep "unlocked" in a variable of their own, set by the use
//!   of a holotape that the finder has, and talk from their GameMode block;
//! - a guest without the holotape reads the host's variable and triggers a talk request;
//! - the unit's store is within a guest's reach without Party mode: its greeting (INFO
//!   0x01011DB1) offers a question (INFO 0x01011DB8) that offers the topic 0x01011D9C, whose
//!   lines open the barter menu [observed: `fnvtool dialogue lines`].
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the tests print why they were skipped and pass.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::HostStory;
use fnv_game::game::{menus, ActMode, Game, GameConfig, InstKey};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

const MASTERS: [&str; 2] = ["FalloutNV.esm", "OldWorldBlues.esm"];
const UNIT: FormId = FormId(0x0100_E6F7);
const UNIT_SCRIPT: FormId = FormId(0x0100_F075);
/// The unit's vendor [documented: barter-menu.md §4, NPC_ in the two-master load order].
const UNIT_VENDOR: FormId = FormId(0x0100_F061);
const LIGHT: FormId = FormId(0x0100_C8C3);
const LIGHT_SCRIPT: FormId = FormId(0x0100_F073);
/// The appliances' dialogue quest and its script: whether they talk.
const BUDDIES: FormId = FormId(0x0100_E6F2);
const BUDDIES_SCRIPT: FormId = FormId(0x0100_E705);
/// The question about the store, and the topic that opens it.
const T_ASK: FormId = FormId(0x0101_1DA1);
const T_STORE: FormId = FormId(0x0101_1D9C);

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir_with(&MASTERS)
}

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins: Vec<Plugin> = MASTERS.iter().map(|m| Plugin::open(dir.join(m)).unwrap()).collect();
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&fp).unwrap(), &j, &refs);
    Loaded { data, forms, refs }
}

fn game(l: &Loaded, guest: bool) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig { answer_ok_boxes: true, ..GameConfig::default() });
    g.new_game();
    g.coop_guest = guest;
    g.world_logic_off = guest;
    if guest {
        g.story_plugins = vec![0, 1];
    }
    g
}

fn ix(l: &Loaded, script: FormId, name: &str) -> u16 {
    l.data.script(script).and_then(|s| s.var_index(name)).unwrap_or_else(|| panic!("{script} has {name}"))
}

/// The story of a host that has the unit and the light switch unlocked and talking.
fn hosts(l: &Loaded) -> HostStory {
    let mut host = game(l, false);
    for (r, script, name) in [(UNIT, UNIT_SCRIPT, "bMainComputerUnlocked"), (LIGHT, LIGHT_SCRIPT, "bLightSwitch01Unlocked")] {
        host.store(InstKey::Ref { reference: r }, Some(script), ix(l, script, name), Value::Num(1.0), "test", true);
    }
    host.store(InstKey::Quest { quest: BUDDIES }, Some(BUDDIES_SCRIPT), ix(l, BUDDIES_SCRIPT, "bBuddiesTalk"), Value::Num(1.0), "test", true);
    host.story_view()
}

/// The guest uses `r` by hand. Return the talk target on the tick that asks for it.
fn use_it(g: &mut Game, r: FormId) -> Option<FormId> {
    let mut from = g.events.len();
    g.activate(FormId::PLAYER_REF, r, ActMode::Hand).unwrap();
    assert!(g.guest_own_refs.contains_key(&r), "the guest runs the device after hand use");
    for _ in 0..60 * 3 {
        g.tick();
        for e in &g.events[from..] {
            let EventKind::Activated { reference, by, outcome: Some(o) } = &e.kind else { continue };
            if *reference == r && *by == FormId::PLAYER_REF && o["result"] == "talk" {
                assert_eq!(e.frame, g.frame, "the request came from the delayed action");
                return Some(serde_json::from_value(o["actor"].clone()).unwrap());
            }
        }
        from = g.events.len();
    }
    None
}

#[test]
fn a_guest_uses_the_sinks_unit_and_light_switch_the_host_unlocked() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let story = hosts(&l);
    for (r, script, name) in [(UNIT, UNIT_SCRIPT, "bMainComputerUnlocked"), (LIGHT, LIGHT_SCRIPT, "bLightSwitch01Unlocked")] {
        let unit = l.data.script(script).unwrap();
        assert!(unit.game_mode_activates_itself(), "{script} talks from its GameMode block");
        assert_eq!(story.vars.get(&(r, ix(&l, script, name))), Some(&Value::Num(1.0)), "the host sends {name}");
        // Locked on the host too: no talk.
        let mut g = game(&l, true);
        g.coop_host_story = game(&l, false).story_view();
        assert_eq!(use_it(&mut g, r), None, "{name}: locked for all");
        // The guest's own save has it unlocked, the host's world has not: locked.
        let mut g = game(&l, true);
        g.store(InstKey::Ref { reference: r }, Some(script), ix(&l, script, name), Value::Num(1.0), "test", true);
        g.coop_host_story = game(&l, false).story_view();
        assert_eq!(use_it(&mut g, r), None, "{name}: locked in the host's world");
        let mut g = game(&l, true);
        g.coop_host_story = story.clone();
        assert_eq!(use_it(&mut g, r), Some(r), "{name}: the guest without the holotape triggers a talk request");
        assert_eq!(g.var(InstKey::Ref { reference: r }, ix(&l, script, name)), Value::Num(0.0), "{name}: its own save's stays");
    }
}

/// Without Party mode: a service talk that leads to the store.
#[test]
fn a_guest_reaches_the_units_store_without_party_mode() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = game(&l, true);
    g.coop_host_story = hosts(&l);
    let target = use_it(&mut g, UNIT).expect("the unit asked to talk after the guest used it");
    assert_eq!(target, UNIT);
    assert!(g.script_talks.contains(&target));
    g.start_activated_dialogue(target).expect("the unit's service talk opens");
    assert!(!g.script_talks.contains(&target));
    let vendor = g.dialogue.as_ref().unwrap().actor;
    assert_eq!(g.world.placed.get(vendor).unwrap().base, UNIT_VENDOR);
    for topic in [T_ASK, T_STORE] {
        for _ in 0..20_000 {
            if g.dialogue.as_ref().is_none_or(|c| !c.choices.is_empty()) {
                break;
            }
            g.tick();
        }
        let offered: Vec<FormId> = g.dialogue_choices().iter().map(|c| c.topic).collect();
        let at = offered.iter().position(|t| *t == topic).unwrap_or_else(|| panic!("{topic} is not offered: {offered:X?}"));
        assert!(g.barter_requests.is_empty());
        g.choose(at).unwrap();
    }
    for _ in 0..20_000 {
        if g.menu == Some(menus::BARTER) {
            break;
        }
        g.tick();
    }
    assert_eq!(g.menu, Some(menus::BARTER));
    assert!(matches!(&g.barter_requests[..], [request] if request.merchant == vendor));
}
