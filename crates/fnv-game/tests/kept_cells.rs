//! #10169: a cell the player left stays in memory for a while, and coming back to it runs
//! no OnLoad; one read again runs it (`fnv_game::kept_cells`). On a made-up plugin: a road
//! of exterior cells and five rooms, each with one scripted activator that counts its
//! OnLoads, and a disabled actor on the road.

use crate::common::{a, ex, group, record, script, set, sub, tes4, top, unit, var, z};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, InstKey, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const SCRIPT: u32 = 0x800;
const LAMP: u32 = 0x801;
const GUARD: u32 = 0x802;
const WORLD: u32 = 0x900;
/// The road's cells, by column (-2 to 20) and row (-2 to 2).
const ROAD: u32 = 0x1000;
const ROOMS: u32 = 0x2000;
const LAMPS: u32 = 0x4000;
const GUARD_REF: u32 = 0x6000;

fn road(x: i32, y: i32) -> u32 {
    ROAD + ((x + 2) * 5 + y + 2) as u32
}

fn room(n: u32) -> u32 {
    ROOMS + n
}

fn lamp(cell: u32) -> u32 {
    LAMPS + (cell - ROAD)
}

fn plugin_bytes() -> Vec<u8> {
    let count = set(var(b's', 1), ex(&[var(b's', 1), a("1"), a("+")]));
    let scpt = record(b"SCPT", 0, SCRIPT, &[vec![sub(b"EDID", z("CountsLoads"))], unit(0, &script(&[(0x15, None, count)]), &[(1, "nLoads", 1)], &[])].concat());
    let scri = || sub(b"SCRI", SCRIPT.to_le_bytes().to_vec());
    let acti = record(b"ACTI", 0, LAMP, &[sub(b"EDID", z("Lamp")), scri()]);
    let npcs = [record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, GUARD, &[sub(b"EDID", z("Guard")), scri()])].concat();
    let placed = |sig: &[u8; 4], flags, id: u32, base: u32| record(sig, flags, id, &[sub(b"EDID", z(&if id == GUARD_REF { "GuardREF".into() } else { format!("Lamp{id:X}") })), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let with = |cell: Vec<u8>, id: u32, refs: Vec<u8>| [cell, group(id.to_le_bytes(), 6, &group(id.to_le_bytes(), 9, &refs))].concat();
    let mut outside = Vec::new();
    for x in -2..=20i32 {
        for y in -2..=2i32 {
            let id = road(x, y);
            let mut refs = placed(b"REFR", 0, lamp(id), LAMP);
            if (x, y) == (0, 0) {
                refs.extend(placed(b"ACHR", 0x800, GUARD_REF, GUARD));
            }
            outside.extend(with(record(b"CELL", 0, id, &[sub(b"XCLC", [x.to_le_bytes(), y.to_le_bytes()].concat())]), id, refs));
        }
    }
    let rooms: Vec<u8> = (0..5).flat_map(|n| with(record(b"CELL", 0, room(n), &[sub(b"EDID", z(&format!("Room{n}")))]), room(n), placed(b"REFR", 0, lamp(room(n)), LAMP))).collect();
    let wrld = [record(b"WRLD", 0, WORLD, &[sub(b"EDID", z("Road"))]), group(WORLD.to_le_bytes(), 1, &group([0; 4], 4, &group([0; 4], 5, &outside)))].concat();
    [tes4(), top(b"SCPT", &scpt), top(b"NPC_", &npcs), top(b"ACTI", &acti), top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &rooms))), top(b"WRLD", &wrld)].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture(ini: &str) -> Fixture {
    let functions = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let plugins = vec![Plugin::parse(&plugin_bytes(), "KeptCells.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, table, &j, &refs);
    data.ini_texts = vec![ini.into()];
    Fixture { data, forms, refs }
}

fn cfg() -> GameConfig {
    GameConfig { strict: true, ..GameConfig::default() }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), cfg())
}

fn run(g: &mut Game, src: &str) {
    g.run_source(src, RunCtx::default()).unwrap();
}

fn enter(g: &mut Game, cell: u32) {
    g.player_entered(Some(FormId(cell)));
    g.tick();
}

/// Walk along the road's middle, a cell at a time.
fn walk(g: &mut Game, from: i32, to: i32) {
    let step = (to - from).signum();
    let mut x = from;
    while x != to {
        x += step;
        enter(g, road(x, 0));
    }
}

fn loads(g: &Game, r: u32) -> f64 {
    match g.var(InstKey::Ref { reference: FormId(r) }, 1) {
        Value::Num(n) => n,
        v => panic!("{v:?}"),
    }
}

/// In and out: nothing runs again outside, however many rooms, until the buffer is purged.
#[test]
fn a_visit_indoors_keeps_the_road() {
    let f = fixture("");
    let mut g = game(&f);
    let outside = lamp(road(0, 0));
    enter(&mut g, road(0, 0));
    assert_eq!(loads(&g, outside), 1.0);
    for rooms in 1..=5 {
        for n in 0..rooms {
            enter(&mut g, room(n));
        }
        enter(&mut g, road(0, 0));
        assert_eq!(loads(&g, outside), 1.0, "{rooms} rooms");
    }
    enter(&mut g, room(0));
    run(&mut g, "PurgeCellBuffers");
    assert_eq!(g.kept_cells().count(), 0);
    enter(&mut g, road(0, 0));
    assert_eq!(loads(&g, outside), 2.0, "purged: read again");
}

/// A room is kept after one or two others, and read again after three.
#[test]
fn three_rooms_are_kept() {
    for (others, times) in [(1, 1.0), (2, 1.0), (3, 2.0), (4, 2.0)] {
        let f = fixture("");
        let mut g = game(&f);
        for n in 0..=others {
            enter(&mut g, room(n));
        }
        enter(&mut g, room(0));
        assert_eq!(loads(&g, lamp(room(0))), times, "{others} other rooms");
    }
}

/// Walking away and back: 11 cells beside the 25 around the player are kept, the last
/// left. In a straight walk those are the two rows left last and one cell of the third.
#[test]
fn a_long_walk_drops_what_was_left_first() {
    for far in 1..=16 {
        let f = fixture("");
        let mut g = game(&f);
        enter(&mut g, road(0, 0));
        walk(&mut g, 0, far);
        walk(&mut g, far, 0);
        let want = if far <= 4 { 1.0 } else { 2.0 };
        assert_eq!(loads(&g, lamp(road(0, 0))), want, "{far} cells away");
    }
}

/// The two INI numbers.
#[test]
fn the_buffers_sizes_are_the_inis() {
    let f = fixture("[General]\nuExterior Cell Buffer=25\nuInterior Cell Buffer=1\n");
    let mut g = game(&f);
    enter(&mut g, room(0));
    enter(&mut g, room(1));
    enter(&mut g, room(0));
    assert_eq!(loads(&g, lamp(room(0))), 2.0);
    enter(&mut g, road(0, 0));
    walk(&mut g, 0, 3);
    walk(&mut g, 3, 0);
    assert_eq!(loads(&g, lamp(road(0, 0))), 2.0);
}

/// What had no OnLoad yet gets it on the return to a kept cell: a reference enabled, made
/// or moved there meanwhile. One that had it and was moved there does not run it again.
#[test]
fn those_that_never_ran_it_still_do() {
    let f = fixture("");
    let mut g = game(&f);
    enter(&mut g, road(0, 0));
    enter(&mut g, room(0));
    assert_eq!(loads(&g, GUARD_REF), 0.0, "a disabled actor");
    run(&mut g, "GuardREF.Enable");
    run(&mut g, &format!("Lamp{:X}.PlaceAtMe Lamp 1", lamp(road(0, 0))));
    let made = *g.moved.iter().next_back().expect("made");
    // One from a cell never seen, and the room's own.
    let (unseen, seen) = (lamp(road(15, 0)), lamp(room(0)));
    for r in [unseen, seen] {
        run(&mut g, &format!("Lamp{r:X}.MoveTo Lamp{:X}", lamp(road(1, 0))));
    }
    g.tick();
    assert_eq!((loads(&g, made.0), loads(&g, unseen), loads(&g, seen)), (0.0, 0.0, 1.0));
    for _ in 0..2 {
        enter(&mut g, road(0, 0));
        assert_eq!((loads(&g, GUARD_REF), loads(&g, made.0), loads(&g, unseen)), (1.0, 1.0, 1.0));
        assert_eq!((loads(&g, seen), loads(&g, lamp(road(0, 0)))), (1.0, 1.0));
        enter(&mut g, room(0));
    }
}

/// Enabled the moment the player leaves, its OnLoad waits for the return.
#[test]
fn one_enabled_as_the_player_leaves_runs_it_on_the_return() {
    let f = fixture("");
    let mut g = game(&f);
    enter(&mut g, road(0, 0));
    run(&mut g, "GuardREF.Enable");
    enter(&mut g, room(0));
    assert_eq!(loads(&g, GUARD_REF), 0.0);
    enter(&mut g, road(0, 0));
    assert_eq!(loads(&g, GUARD_REF), 1.0);
}

/// A loaded save starts with nothing kept; a cell reset while it was kept runs it too.
#[test]
fn a_loaded_save_and_a_reset_cell_run_it() {
    let f = fixture("");
    let mut g = game(&f);
    enter(&mut g, room(0));
    enter(&mut g, room(1));
    let snap = g.snapshot();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    let mut back = fnv_extender::restore(&f.data, world, cfg(), &snap).unwrap();
    enter(&mut back, room(0));
    assert_eq!(loads(&back, lamp(room(0))), 2.0, "loaded: read again");
    g.forms.expired_cells.insert(FormId(room(0)));
    enter(&mut g, room(0));
    assert_eq!(loads(&g, lamp(room(0))), 2.0, "reset");
}

/// Co-op: the cells loaded for a guest do not push out the host's own.
#[test]
fn a_guests_cells_do_not_fill_the_hosts_buffer() {
    let f = fixture("");
    let mut g = game(&f);
    enter(&mut g, road(0, 0));
    g.set_coop_cells([FormId(road(12, 0))].into());
    enter(&mut g, room(0));
    enter(&mut g, road(0, 0));
    assert_eq!(loads(&g, lamp(road(0, 0))), 1.0);
    // The guest leaves and the host walks there: it was kept.
    g.set_coop_cells(Default::default());
    assert_eq!(loads(&g, lamp(road(12, 0))), 1.0);
}

/// A count, not a distance: at the same end point the start is kept after a walk along the
/// diagonal and dropped after one round the corner [observed: observer captures p104a,
/// p104b, three cells each way; the made-up road is two high, so two each way and a longer
/// leg here].
#[test]
fn it_is_a_count_of_cells_not_a_distance() {
    let f = fixture("");
    let home = lamp(road(0, 0));
    let mut kept = Vec::new();
    for steps in [&[(1, 1), (2, 2)][..], &[(1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (4, 1), (3, 2), (2, 2)]] {
        let mut g = game(&f);
        for &(x, y) in [(0, 0)].iter().chain(steps) {
            enter(&mut g, road(x, y));
        }
        enter(&mut g, road(0, 0));
        kept.push(loads(&g, home) == 1.0);
    }
    assert_eq!(kept, [true, false]);
}
