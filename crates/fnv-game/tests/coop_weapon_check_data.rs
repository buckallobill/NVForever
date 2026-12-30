//! A co-op guest's own line putting it through the Tops casino's weapon check
//! (`Game::coop_check_in`), and the casino's way out giving its weapons back to it
//! (`Game::coop_check_out`), over FalloutNV.esm's own frisking trigger:
//! - the guest's weapons are held for it, not put into its copy of the host's locker;
//! - the way out gives them back once, and the locker's own contents stay the host's.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{ActMode, Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::Path;

/// The Tops greeter, her frisking trigger (activated by her it moves the player's weapons to
/// the locker, activated by the player at the way out it gives them back) and the locker
/// [observed: FalloutNV.esm REFR 0x001287E8, SCPT 0x001287E2 and 0x001287E4, fnvtool script decompile].
const GREETER: FormId = FormId(0x0012_8594);
const FRISK: FormId = FormId(0x0012_87E8);
const LOCKER: FormId = FormId(0x0012_7D84);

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

fn guest(l: &Loaded) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = true;
    g.world_logic_off = true;
    g.story_plugins = vec![0];
    g
}


fn count(g: &mut Game, who: FormId, item: FormId) -> i32 {
    g.world.item_count(who, item).unwrap_or(0)
}

#[test]
fn a_guest_without_agreed_checks_keeps_its_pistol_at_the_greeter() {
    let Some(dir) = nvf_test_data::data_dir() else { return };
    let l = load(&dir);
    let mut g = guest(&l);
    g.coop_skip_weapon_checks = true;
    let pistol = l.data.edids["weapnv9mmpistol"];
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    g.activate(GREETER, FRISK, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF, pistol), 1);
    assert!(!g.coop_checked.contains_key(&LOCKER));
}

#[test]
fn a_guest_checked_by_its_own_line_gets_its_weapons_back_once_at_the_way_out() {
    let Some(dir) = nvf_test_data::data_dir() else { return };
    let l = load(&dir);
    let mut g = guest(&l);
    let pistol = l.data.edids["weapnv9mmpistol"];
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    let in_locker = count(&mut g, LOCKER, pistol);
    g.activate(GREETER, FRISK, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF, pistol), 0, "the guest hands its pistol over");
    assert!(g.coop_checked.get(&LOCKER).is_some_and(|h| h.iter().any(|(i, ..)| *i == pistol)), "held for it: {:X?}", g.coop_checked.keys());
    assert_eq!(count(&mut g, LOCKER, pistol), in_locker, "not put into its copy of the host's locker");
    g.activate(FormId::PLAYER_REF, FRISK, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF, pistol), 1, "the way out gives it back");
    assert!(!g.coop_checked.contains_key(&LOCKER), "and holds nothing more of it");
    assert_eq!(g.coop_check_out(LOCKER), 0, "its door out finds nothing more to give");
    g.activate(FormId::PLAYER_REF, FRISK, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF, pistol), 1, "leaving again gives nothing more");
    g.activate(GREETER, FRISK, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF, pistol), 0, "checked again on the way back in");
    g.activate(FormId::PLAYER_REF, FRISK, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF, pistol), 1, "and back again, never two");
}

/// The host's verdict at a door is read from the played world, not the script runtime's game
/// (its own world is a stand-in while the engine's systems hold the played one): a locker
/// that holds the host's pistol there means the host is checked.
#[test]
fn the_host_is_checked_by_the_played_worlds_locker_not_the_games_stand_in_world() {
    let Some(dir) = nvf_test_data::data_dir() else { return };
    let l = load(&dir);
    let mut g = guest(&l);
    g.coop_guest = false;
    let pistol = l.data.edids["weapnv9mmpistol"];
    let mut played = World::new(&l.forms, &l.refs, SimConfig::default());
    played.add_item(LOCKER, pistol, 1).unwrap();
    assert!(!g.coop_host_checked(LOCKER), "the game's own stand-in world holds nothing");
    assert!(g.coop_host_checked_in(&played, LOCKER), "the played world's locker holds the host's weapon");
    assert!(g.coop_checkpoint_holds.contains(&LOCKER), "recorded, so the door out gives the guests theirs");
}

/// The Ultra-Luxe's two scripts for one locker (SCPT 0x00165687 and 0x00165689) reach a guest
/// as one check, the one with the exception lists, and its Sneak picks the list.
#[test]
fn the_ultra_luxe_is_one_check_that_keeps_what_the_guests_sneak_allows() {
    use fnv_game::coop::WEAPON_TYPE;
    use fnv_script::ir::{Arg, Stmt};
    use fnv_script::unit::RefSlot;

    let Some(dir) = nvf_test_data::data_dir() else { return };
    let l = load(&dir);
    let locker = FormId(0x0016_569C);
    let me = FormId::PLAYER_REF;
    let typed = l.data.table.by_name("RemoveAllTypedItems").unwrap();
    // Read the alternatives in script order, independently of the door's plan.
    let exceptions = |id| {
        let script = l.data.script(id).expect("frisk script");
        let form = |arg: Option<&Arg>| match arg {
            Some(Arg::Ref(r)) => match script.unit.slot(*r) {
                Some(RefSlot::Form(f)) if f != 0 => Some(FormId(f)),
                _ => None,
            },
            _ => None,
        };
        let mut lists = Vec::new();
        script.program.walk(&mut |s| {
            let Stmt::Call { call } = s else { return };
            if call.opcode != typed || form(call.args.first()) != Some(locker)
                || !matches!(call.on.and_then(|r| script.unit.slot(r)), Some(RefSlot::Form(f)) if f == me.0)
            {
                return;
            }
            let code = match call.args.get(3) {
                Some(Arg::Int(n)) => *n,
                Some(Arg::Float(n)) => *n as i32,
                _ => return,
            };
            if code == WEAPON_TYPE {
                lists.push(form(call.args.get(4)));
            }
        });
        lists
    };
    let scripts = [exceptions(FormId(0x0016_5687)), exceptions(FormId(0x0016_5689))];
    assert!(scripts.iter().any(|parts| !parts.is_empty() && parts.iter().all(Option::is_none)), "the plain check competes for this locker");
    let (high, low) = scripts
        .iter()
        .find_map(|parts| match parts.as_slice() {
            [Some(first), .., Some(last)] => Some((&l.data.form_lists[first], &l.data.form_lists[last])),
            _ => None,
        })
        .expect("the alternative check has high and low lists");
    let checks = fnv_game::coop::weapon_checks_of(&l.data);
    let at: Vec<_> = checks.iter().filter(|c| c.container == locker).collect();
    assert_eq!(at.len(), 1, "one check at the locker: {at:X?}");

    let eligible = |item: &FormId| {
        l.forms.item(*item).is_some_and(|i| i.kind == fnv_sim::forms::ItemKind::Weapon && !i.non_playable)
            && !l.forms.is_quest_item(*item)
    };
    let advanced = high.iter().copied().find(|i| eligible(i) && !low.contains(i)).expect("a high-only weapon");
    let basic = low.iter().copied().find(eligible).expect("a low-list weapon");
    let ordinary = l.forms.bases.keys().copied().find(|i| eligible(i) && !low.contains(i) && !high.contains(i)).expect("a weapon on neither list");
    for (sneak, keep) in [(1, low), (91, high)] {
        let mut g = guest(&l);
        g.run_source(&format!("player.SetActorValue Sneak {sneak}"), Default::default()).unwrap();
        let weapons = [basic, advanced, ordinary];
        for item in weapons {
            assert_eq!(count(&mut g, me, item), 0);
            g.world.add_item(me, item, 2).unwrap();
        }
        g.coop_weapon_check_in(at[0]);
        for item in weapons {
            let held: i32 = g.coop_checked[&locker].iter().filter(|s| s.0 == item).map(|s| s.1).sum();
            let kept = if keep.contains(&item) { 2 } else { 0 };
            assert_eq!((count(&mut g, me, item), held), (kept, 2 - kept), "Sneak {sneak}, {item}");
        }
        g.coop_check_out(locker);
        for item in weapons {
            assert_eq!(count(&mut g, me, item), 2, "returned at Sneak {sneak}, {item}");
        }
        assert_eq!(g.coop_check_out(locker), 0);
    }
}
