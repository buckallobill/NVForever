//! xNVSE GetCurrentHealth / SetCurrentHealth on weapon and armour references placed in the
//! world (#1951), on a synthetic plugin written for the test (no game data, made-up
//! names): a placed weapon reads its XHLP condition, a condition set on it stays on the
//! reference through a save, and picking it up carries it into the inventory.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{ActMode, Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const GUN: u32 = 0x800;
const VEST: u32 = 0x801;
const CELL: u32 = 0x200;
/// The gun placed with XHLP 0.4.
const GUN_REF: u32 = 0x300;
/// The vest placed without XHLP.
const VEST_REF: u32 = 0x301;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn refr(fid: u32, base: u32, extra: Vec<fnv_esm::raw::Subrecord>) -> Vec<u8> {
    let mut subs = vec![sub(b"NAME", base.to_le_bytes().to_vec())];
    subs.extend(extra);
    subs.push(sub(b"DATA", vec![0; 24]));
    record(b"REFR", 0, fid, &subs)
}

fn plugin_bytes() -> Vec<u8> {
    // WEAP DATA: value, health, weight, damage, clip [documented: schemas/fnv
    // objects.json]; full health 200.
    let wdata = [0i32.to_le_bytes().to_vec(), 200i32.to_le_bytes().to_vec(), 1.0f32.to_le_bytes().to_vec(), vec![0; 3]].concat();
    let mut dnam = 3u32.to_le_bytes().to_vec();
    dnam.resize(204, 0);
    let gun = record(b"WEAP", 0, GUN, &[sub(b"EDID", z("TestGun")), sub(b"DATA", wdata), sub(b"DNAM", dnam)]);
    // ARMO DATA: value, health, weight; full health 50.
    let adata = [5i32.to_le_bytes().to_vec(), 50i32.to_le_bytes().to_vec(), 1.0f32.to_le_bytes().to_vec()].concat();
    let bmdt = [(1u32 << 2).to_le_bytes().to_vec(), vec![0; 4]].concat();
    let vest = record(b"ARMO", 0, VEST, &[sub(b"EDID", z("TestVest")), sub(b"BMDT", bmdt), sub(b"DATA", adata)]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let temp = [refr(GUN_REF, GUN, vec![sub(b"XHLP", 0.4f32.to_le_bytes().to_vec())]), refr(VEST_REF, VEST, vec![])].concat();
    let label = CELL.to_le_bytes();
    let children = group(label, 6, &group(label, 9, &temp));
    [
        tes4(),
        top(b"WEAP", &gun),
        top(b"ARMO", &vest),
        top(b"NPC_", &[
            record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]),
            record(b"NPC_", 0, 0x852, &[sub(b"EDID", z("TestRunner")), sub(b"DATA", [80i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]),
        ].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

fn fixture() -> Fixture {
    from_plugins(&[Plugin::parse(&plugin_bytes(), "ItemRefHealth.esm".into()).unwrap()])
}

fn from_plugins(plugins: &[Plugin]) -> Fixture {
    let lo = LoadOrder::new(plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game<'a>(f: &'a Fixture, world: World<'a>) -> Game<'a> {
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

/// `body` called on reference `r` (its implicit calling reference).
fn on(g: &mut Game, r: u32, body: &str) -> f64 {
    let ctx = RunCtx { self_ref: Some(FormId(r)), ..RunCtx::default() };
    match g.run_query(&format!("Begin Function {{ }}\nSetFunctionValue ({body})\nEnd\n"), ctx).unwrap_or_else(|e| panic!("{body}: {e}")) {
        XVal::Num(x) => x,
        v => panic!("{body}: {v:?}"),
    }
}

fn run(g: &mut Game, r: u32, body: &str) {
    let ctx = RunCtx { self_ref: Some(FormId(r)), ..RunCtx::default() };
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), ctx).unwrap_or_else(|e| panic!("{body}: {e}"));
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

fn place(g: &mut Game, args: &str) -> u32 {
    let src = format!("Begin Function {{}}\nref made\nlet made := Player.PlaceAtMeHealthPercent {args}\nSetFunctionValue made\nEnd\n");
    let XVal::Ref(id) = g.run_query(&src, RunCtx::default()).unwrap() else { panic!("expected reference for {args}") };
    id
}

#[test]
fn placed_condition_is_per_item_and_returns_the_last_reference() {
    let f = fixture();
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    let last = place(&mut g, "TestGun 0.5 2 12 3");
    let guns: Vec<_> = g.world.created().filter(|(_, s)| s.base == FormId(GUN)).map(|(r, s)| (r.0, s.count)).collect();
    assert_eq!(guns.len(), 2);
    assert_eq!(guns[1].0, last);
    for (r, count) in guns {
        assert_eq!(count, 1);
        assert!(close(on(&mut g, r, "GetCurrentHealth"), 100.0));
    }
    for (args, hp) in [("TestGun 0.4 1", 80.0), ("TestVest 0.0 1", 0.0), ("TestVest 1.5 1", 75.0)] {
        let r = place(&mut g, args);
        assert!(close(on(&mut g, r, "GetCurrentHealth"), hp));
    }
    let before = g.world.last_created();
    for args in ["TestCell 0.5 1", "0 0.5 1"] {
        assert_eq!(place(&mut g, args), 0);
        assert_eq!(g.world.last_created(), before);
    }
}

#[test]
fn winning_health_and_remapped_base_drive_the_same_command() {
    let header = record(b"TES4", 0, 0, &[
        sub(b"HEDR", [1.34_f32.to_le_bytes(), 0_u32.to_le_bytes(), 0x800_u32.to_le_bytes()].concat()),
        sub(b"MAST", z("ItemRefHealth.esm")), sub(b"DATA", vec![0; 8]),
    ]);
    let armour = |id, name: &str, hp: i32| record(b"ARMO", 0, id, &[
        sub(b"EDID", z(name)), sub(b"BMDT", vec![0; 8]),
        sub(b"DATA", [5i32.to_le_bytes(), hp.to_le_bytes(), 1.0f32.to_le_bytes()].concat()),
    ]);
    let patch = [header, top(b"ARMO", &[armour(VEST, "NeueWeste", 90), armour(0x0100_0B51, "AndereWeste", 120)].concat())].concat();
    let f = from_plugins(&[
        Plugin::parse(&plugin_bytes(), "ItemRefHealth.esm".into()).unwrap(),
        Plugin::parse(&tes4(), "Spacer.esm".into()).unwrap(),
        Plugin::parse(&patch, "Changed.esp".into()).unwrap(),
    ]);
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    for (args, base, hp) in [("NeueWeste 0.5 1", VEST, 45.0), ("AndereWeste 0.5 1", 0x0200_0B51, 60.0)] {
        let r = place(&mut g, args);
        assert_eq!(g.world.peek(FormId(r)).unwrap().base, FormId(base));
        assert!(close(on(&mut g, r, "GetCurrentHealth"), hp));
    }
}

#[test]
fn actor_health_is_untouched_and_force_run_survives_reload() {
    let f = fixture();
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    for pct in ["0.0", "0.5", "1.5"] {
        let r = place(&mut g, &format!("TestRunner {pct} 1"));
        assert!(close(on(&mut g, r, "GetDead"), 0.0));
        assert!(close(on(&mut g, r, "GetHealthPercentage"), 1.0));
        assert_eq!(g.world.peek(FormId(r)).unwrap().extra.condition, None);
    }
    let actors = [FormId::PLAYER_REF.0, g.world.last_created().unwrap().0];
    for r in actors {
        assert!(close(on(&mut g, r, "GetForceRun"), 0.0));
        for (flag, expected) in [(1, 1.0), (0, 0.0), (2, 1.0)] {
            assert!(close(on(&mut g, r, &format!("SetForceRun {flag}")), 1.0));
            assert!(close(on(&mut g, r, "GetForceRun"), expected));
        }
    }
    let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
    let snap: fnv_game::game::GameSnapshot = serde_json::from_slice(&bytes).unwrap();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    let mut loaded = fnv_extender::restore(&f.data, world, g.cfg, &snap).unwrap();
    for r in actors {
        assert!(close(on(&mut loaded, r, "GetForceRun"), 1.0));
    }
    loaded.run_console_line("Player.SetForceRun 0", RunCtx::default()).unwrap();
    assert!(close(on(&mut loaded, actors[0], "GetForceRun"), 0.0));
    assert!(close(on(&mut loaded, actors[1], "GetForceRun"), 1.0));
}

#[test]
fn console_words_resolve_the_vanilla_opcodes_and_reject_an_absent_base() {
    use fnv_game::functions::console::call_words;
    use fnv_script::vm::Value;

    let f = fixture();
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    let player = Some(FormId::PLAYER_REF);
    let before = g.world.last_created();
    let args = ["0100ABCD".to_owned(), "0.5".into(), "2".into()];
    let result = call_words(&mut g, player, "PlaceAtMeHealthPercent", &args, "console").unwrap();
    assert_eq!((result.opcode, result.value), (0x11BD, Value::NONE));
    assert_eq!(g.world.last_created(), before);
    for (name, opcode, args, expected) in [
        ("SetForceRun", 0x10D1, vec!["2".to_owned()], Value::Num(1.0)),
        ("GetForceRun", 0x10D0, vec![], Value::Num(1.0)),
        ("ResetFallDamageTimer", 0x1134, vec![], Value::ZERO),
    ] {
        let result = call_words(&mut g, player, name, &args, "console").unwrap();
        assert_eq!((result.opcode, result.value, result.stub), (opcode, expected, None));
    }
    assert!(g.unhandled.is_empty());
}

#[test]
fn vanilla_fall_reset_returns_zero_without_requesting_a_physics_reset() {
    let f = fixture();
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    let r = FormId::PLAYER_REF;
    g.gaps.air_times.insert(r, 0.25);
    g.other.jip11.fall_time_remaining.insert(r, 3.5);
    assert!(close(on(&mut g, r.0, "ResetFallDamageTimer"), 0.0));
    g.run_console_line("Player.ResetFallDamageTimer", RunCtx::default()).unwrap();
    assert!(close(on(&mut g, r.0, "GetFallTimeElapsed"), 0.25));
    assert!(close(on(&mut g, r.0, "GetFallTimeRemaining"), 3.5));
    assert!(!g.other.jip11.fall_resets.contains(&r));
    run(&mut g, r.0, "ResetFallTime");
    assert!(g.other.jip11.fall_resets.contains(&r));
}

#[test]
fn a_placed_weapon_reads_its_xhlp_condition() {
    let f = fixture();
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    // Before the reference has a state (read from the placement) and after; reading
    // gives it none.
    assert!(g.world.peek(FormId(GUN_REF)).is_none());
    let hp = on(&mut g, GUN_REF, "GetCurrentHealth");
    assert!(close(hp, 80.0), "200 x 0.4, got {hp}");
    assert!(g.world.peek(FormId(GUN_REF)).is_none(), "a read leaves the reference without a state");
    g.world.get(FormId(GUN_REF)).unwrap();
    let hp = on(&mut g, GUN_REF, "GetCurrentHealth");
    assert!(close(hp, 80.0), "200 x 0.4 with a state, got {hp}");
    // Without XHLP: full health.
    assert!(close(on(&mut g, VEST_REF, "GetCurrentHealth"), 50.0));
}

#[test]
fn a_condition_set_on_a_placed_weapon_is_kept_through_a_save_and_a_pick_up() {
    let f = fixture();
    let mut g = game(&f, World::new(&f.forms, &f.refs, SimConfig::default()));
    run(&mut g, GUN_REF, "SetCurrentHealth 50");
    assert!(close(on(&mut g, GUN_REF, "GetCurrentHealth"), 50.0));
    // Clamped to full health.
    run(&mut g, VEST_REF, "SetCurrentHealth 80");
    assert!(close(on(&mut g, VEST_REF, "GetCurrentHealth"), 50.0));
    run(&mut g, VEST_REF, "SetCurrentHealth 10");

    // A save and a load keep it on the reference.
    let snap = g.world.snapshot();
    assert_eq!(snap.refs[&FormId(GUN_REF)].extra.condition, Some(0.25));
    drop(g);
    let world = World::restore(&f.forms, &f.refs, &snap).unwrap();
    let mut g = game(&f, world);
    assert!(close(on(&mut g, GUN_REF, "GetCurrentHealth"), 50.0));
    assert!(close(on(&mut g, VEST_REF, "GetCurrentHealth"), 10.0));

    // Picked up, the inventory entry carries the condition set.
    g.activate(FormId::PLAYER_REF, FormId(GUN_REF), ActMode::Hand).unwrap();
    let inv = g.world.inventory_mut(FormId::PLAYER_REF).unwrap();
    let cond: Vec<Option<f32>> = inv.groups().filter(|(i, _, _)| *i == FormId(GUN)).map(|(_, e, _)| e.condition).collect();
    assert_eq!(cond, vec![Some(0.25)]);
}

/// The .357 revolver placed in the Prospector Saloon (0x00106643, XHLP 0.4) reads 40 % of
/// its full health. Needs the game data, which is never in the repository: set
/// `FNVLAB_DATA_DIR` to the game's `Data` folder; without it the test prints why it was
/// skipped and passes.
#[test]
fn the_saloon_revolver_reads_forty_percent() {
    let Some(dir) = nvf_test_data::data_dir() else { return };
    let plugins = vec![Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    const REVOLVER: u32 = 0x0010_6643;
    let full = on(&mut g, REVOLVER, "GetBaseHealth");
    let hp = on(&mut g, REVOLVER, "GetCurrentHealth");
    assert!(full > 0.0 && close(hp / full, 0.4), "{hp} of {full}");
}
