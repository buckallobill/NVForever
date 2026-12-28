//! What a co-op guest is offered by an unhired companion, over FalloutNV.esm's own Boone
//! and Veronica (`fnv_game::coop_companions`): a hire line is found as a companion line and
//! offered to a guest beside the companion once a talk with it leads there in the host's
//! world (`Game::coop_hire_way`); taken over the wire, that talk's lines run first (#8570).
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::GameConfig;
use fnv_game::{Game, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// Craig Boone's placed reference, and the line that hires him (`SetPlayerTeammate 1`;
/// its only condition `GetIsID Boone`) [observed: FalloutNV.esm, `fnvtool esm decode`].
const BOONE_REF: FormId = FormId(0x0009_6BCE);
const HIRE_LINE: FormId = FormId(0x0015_F30D);
/// The topic his hire line answers (INFO 0x0009656B offers it); no top-level topic: his quest's talk teaches it (INFO 0x00096526's Add Topics)
/// [observed: FalloutNV.esm, `fnvtool esm decode`].
const COME_WITH_ME: FormId = FormId(0x0009_64E5);
const GUEST: u64 = 7;
/// Veronica's placed reference; her first hire (INFO 0x00147789, reached through her
/// introduction, its only condition `GetIsID Veronica`); her first greeting, whose result
/// sets `VVeronicaBoSRepWarn1` (GLOB 0x00167161) above 0; and the Hidden Valley dialogue
/// quest whose `HowPlayerEntered` her introduction's INFO 0x001467A9 asks for
/// [observed: FalloutNV.esm, `fnvtool esm decode`].
const VERONICA_REF: FormId = FormId(0x000E_32A9);
const VERONICA_HIRE: FormId = FormId(0x0014_7789);
const VERONICA_GREETING: FormId = FormId(0x0014_67AC);
const BOS_REP_WARN1: FormId = FormId(0x0016_7161);

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

#[test]
fn a_guest_beside_an_unhired_boone_is_offered_his_hire_line_once_his_talk_leads_there() {
    let Some(dir) = data_dir() else { return };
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
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    g.new_game();
    g.world.set_enabled(BOONE_REF, true).ok();

    let lines = g.coop_companion_lines();
    let line = lines.lines.get(&HIRE_LINE).copied();
    assert!(line.is_some_and(|l| l.hires), "the hire line is a hire line: {line:?}");
    // The guest stands 28 units from him, in his space.
    stand_beside(&mut g, BOONE_REF);
    assert!(g.coop_in_reach(GUEST, BOONE_REF));
    // A new game: no talk with him leads to his hire yet (the topic it answers is taught by
    // his quest's talk), so it is not offered, as the original's player cannot hire him.
    assert_eq!(g.coop_hire_way(BOONE_REF, HIRE_LINE), None);
    assert!(!g.coop_offers_for(GUEST, BOONE_REF).contains(&HIRE_LINE));
    // Once the host's world knows the topic, it is.
    g.player.topics.learn(&[COME_WITH_ME]);
    // INFO 0x0009656B offers the topic whose answer
    // (0x000964EA) goes on to his hire line as its follow-up (TCFU) [observed:
    // FalloutNV.esm, `fnvtool esm decode`].
    let way = g.coop_hire_way(BOONE_REF, HIRE_LINE);
    assert!(way.as_ref().is_some_and(|w| w.ends_with(&[FormId(0x0009_656B), FormId(0x0009_64EA)])), "his way: {way:X?}");
    let offers = g.coop_offers_for(GUEST, BOONE_REF);
    assert!(offers.contains(&HIRE_LINE), "Boone offers his hire line to the guest: {offers:X?}");
    // Restrained (a test aid's SetRestrained 1, as in the pair run), he still does.
    let args = ["1".to_string()];
    fnv_game::functions::console::call_words(&mut g, Some(BOONE_REF), "SetRestrained", &args, "test").unwrap();
    let offers = g.coop_offers_for(GUEST, BOONE_REF);
    assert!(offers.contains(&HIRE_LINE), "a restrained Boone offers it too: {offers:X?}");
    // A guest's game, told of the offer, opens a conversation on it and not "nothing to trade".
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut guest = fnv_extender::new_game(&data, world, GameConfig::default());
    guest.new_game();
    guest.coop_guest = true;
    guest.world.set_enabled(BOONE_REF, true).ok();
    guest.coop_view.offers.insert(BOONE_REF, offers);
    let opened = guest.start_dialogue(BOONE_REF, None);
    assert!(opened.is_ok(), "the guest talks to Boone: {opened:?}");
}

#[test]
fn veronica_hired_over_the_wire_has_her_introduction_run_first_so_her_quit_check_is_armed() {
    let Some(dir) = data_dir() else { return };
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
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    g.new_game();
    g.world.set_enabled(VERONICA_REF, true).ok();
    // Her introduction's INFO 0x001467A9 asks that the player has been inside the bunker.
    let hv = g.data.by_edid("VDialogueHiddenValley").expect("VDialogueHiddenValley");
    let (key, script) = g.instance_of(hv).expect("its script");
    let index = g.data.script(script).and_then(|c| c.var_index("HowPlayerEntered")).expect("HowPlayerEntered");
    g.store(key, Some(script), index, fnv_script::vm::Value::Num(1.0), "test", false);
    stand_beside(&mut g, VERONICA_REF);

    let way = g.coop_hire_way(VERONICA_REF, VERONICA_HIRE);
    assert!(way.as_ref().is_some_and(|w| w.first() == Some(&VERONICA_GREETING)), "her way starts at her first greeting: {way:X?}");
    assert!(g.coop_offers_for(GUEST, VERONICA_REF).contains(&VERONICA_HIRE));
    assert_eq!(g.world.global(BOS_REP_WARN1).ok(), Some(0.0), "unset before she is met");
    // Taken over the wire (the guest never walked her talk in the host's world): the
    // introduction's lines run first, her greeting's result among them.
    assert_eq!(g.coop_companion_line(GUEST, VERONICA_REF, VERONICA_HIRE), Ok(true));
    assert!(g.world.global(BOS_REP_WARN1).is_ok_and(|v| v > 0.0), "her greeting set the second warning's threshold");
    assert_eq!(g.coop_party.leader_of(VERONICA_REF), Some(GUEST));
}

/// The guest stands 28 units from `actor`, in its space.
fn stand_beside(g: &mut Game, actor: FormId) {
    let (space, at) = {
        let s = g.world.peek(actor).unwrap();
        (g.world.placed.world_of(s.cell.unwrap()).unwrap_or(s.cell.unwrap()), s.pos)
    };
    g.coop_party.set_spots(std::collections::BTreeMap::from([(GUEST, (space, [at[0] + 28.0, at[1], at[2]]))]));
}
