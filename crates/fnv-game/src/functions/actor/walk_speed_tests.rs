use crate::actor_values::SPEED_MULTIPLIER;
use crate::combat::{LEFT_MOBILITY, RIGHT_MOBILITY};
use crate::common::*;
use crate::cond::{Cmp, Condition, Operand, RunOn};
use crate::connections::{opcode_status, Status};
use crate::functions::Ctx;
use crate::game::{Game, GameConfig};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::{Value, XVal};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};
use std::path::Path;

const CELL: u32 = 0x900;
const NPC: u32 = 0x810;
const LEVELED_NPC: u32 = 0x820;
const CREATURE: u32 = 0x830;
const LEVELED_CREATURE: u32 = 0x831;
const CONTAINER: u32 = 0x840;
const ACTIVATOR: u32 = 0x841;
const GMST_MOVE_BASE: u32 = 0x850;
const HEAVY_ARMOR: u32 = 0x860;
const PISTOL: u32 = 0x870;
const RIFLE: u32 = 0x871;

fn placed(sig: &[u8; 4], id: u32, base: u32) -> Vec<u8> {
    record(sig, 0, id, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn list(sig: &[u8; 4], id: u32, entry: u32) -> Vec<u8> {
    record(sig, 0, id, &[sub(b"LVLO", u32s(&[1, entry, 1]))])
}

fn gmst_f32(id: u32, name: &str, value: f32) -> Vec<u8> {
    let mut edid = name.as_bytes().to_vec();
    edid.push(0);
    record(b"GMST", 0, id, &[sub(b"EDID", edid), sub(b"DATA", value.to_le_bytes().to_vec())])
}

fn heavy_body_armor(id: u32) -> Vec<u8> {
    // BMDT: biped flags (upper body = 0x04) + general flags (Heavy = 0x80).
    let mut bmdt = vec![0u8; 8];
    bmdt[0..4].copy_from_slice(&0x0000_0004u32.to_le_bytes());
    bmdt[4] = 0x80;
    record(b"ARMO", 0, id, &[sub(b"BMDT", bmdt)])
}

fn acbs(speed: u16) -> fnv_esm::raw::Subrecord {
    let mut d = 0u32.to_le_bytes().to_vec();
    for v in [0u16, 0, 1, 0, 0, speed] {
        d.extend(v.to_le_bytes());
    }
    d.extend(0f32.to_le_bytes());
    d.extend(0i16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    sub(b"ACBS", d)
}

fn build_plugin(base_speed_gmst: Option<f32>) -> Vec<u8> {
    let refs = [
        placed(b"ACHR", 0x901, NPC),
        placed(b"ACHR", 0x902, LEVELED_NPC),
        placed(b"ACRE", 0x903, CREATURE),
        placed(b"ACRE", 0x904, LEVELED_CREATURE),
        placed(b"REFR", 0x905, CONTAINER),
        placed(b"REFR", 0x906, ACTIVATOR),
    ]
    .concat();
    let cells = [record(b"CELL", 0, CELL, &[]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    let mut parts = vec![
        tes4(),
        top(
            b"NPC_",
            &[
                record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[acbs(100)]),
                record(b"NPC_", 0, NPC, &[acbs(100)]),
            ]
            .concat(),
        ),
        top(b"CREA", &record(b"CREA", 0, CREATURE, &[acbs(125)])),
        top(b"LVLN", &list(b"LVLN", LEVELED_NPC, NPC)),
        top(b"LVLC", &list(b"LVLC", LEVELED_CREATURE, CREATURE)),
        top(b"CONT", &record(b"CONT", 0, CONTAINER, &[])),
        top(b"ACTI", &record(b"ACTI", 0, ACTIVATOR, &[])),
        top(b"ARMO", &heavy_body_armor(HEAVY_ARMOR)),
        top(b"WEAP", &[record(b"WEAP", 0, PISTOL, &[]), record(b"WEAP", 0, RIFLE, &[])].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ];
    if let Some(speed) = base_speed_gmst {
        parts.push(top(b"GMST", &gmst_f32(GMST_MOVE_BASE, "fMoveBaseSpeed", speed)));
    }
    parts.concat()
}

fn assert_walk_speed(g: &mut Game, receiver: Option<FormId>, expected: f64) {
    let ctx = Ctx {
        unit: "walk speed".into(),
        opcode: 0x108E,
        on: receiver,
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    };
    let Value::Num(actual) = g.call_function(&ctx, &[]) else {
        panic!("GetWalkSpeed did not return a number for {receiver:?}");
    };
    assert!((actual - expected).abs() < 1e-6, "receiver={receiver:?} actual={actual} expected={expected}");

    let eq = Condition {
        cmp: Cmp::Eq,
        or: false,
        run_on: RunOn::Subject,
        function: 142,
        params: Vec::new(),
        rhs: Operand::Value(expected),
    };
    assert!(g.conditions_pass(&[eq], receiver, None, "walk speed eq"), "receiver={receiver:?}");

    let neq = Condition {
        cmp: Cmp::Eq,
        or: false,
        run_on: RunOn::Subject,
        function: 142,
        params: Vec::new(),
        rhs: Operand::Value(expected + 1.0),
    };
    assert!(!g.conditions_pass(&[neq], receiver, None, "walk speed neq"), "receiver={receiver:?}");
}

#[test]
fn script_and_condition_compute_actor_walk_speed_and_zero_non_actors() {
    let bytes = build_plugin(None);
    let plugins = [Plugin::parse(&bytes, "WalkSpeed.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let catalogue = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(path).unwrap(), &catalogue, &refs);
    assert_eq!(opcode_status(&data.table, 0x108E), (Status::Registered, None));

    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    let player = FormId::PLAYER_REF;

    // Default fMoveBaseSpeed (77.0) with SpeedMult 100, unarmored, whole legs.
    assert_walk_speed(&mut g, Some(player), 77.0);
    assert_eq!(
        g.run_query("Begin Function {}\nSetFunctionValue (Player.GetWalkSpeed)\nEnd\n", Default::default()).unwrap(),
        XVal::Num(77.0)
    );

    // Placed NPC_, LVLN, CREA (ACBS speed_mult 125), and LVLC all resolve as actors.
    for (actor_ref, expected) in [(0x901, 77.0), (0x902, 77.0), (0x903, 77.0 * 1.25), (0x904, 77.0 * 1.25)] {
        assert_walk_speed(&mut g, Some(FormId(actor_ref)), expected);
    }

    // Non-actors, FormId(0), unknown refs, and omitted receivers read 0.0.
    for non_actor in [Some(FormId(0x905)), Some(FormId(0x906)), Some(FormId(0)), Some(FormId(0xFFF)), None] {
        assert_walk_speed(&mut g, non_actor, 0.0);
    }

    // SpeedMult scaling (150 -> 1.5x, 0 -> 0.0).
    let npc = FormId(0x901);
    g.extra.entry(npc).or_default().actor_values.insert(SPEED_MULTIPLIER, 150.0);
    assert_walk_speed(&mut g, Some(npc), 77.0 * 1.5);
    g.extra.entry(npc).or_default().actor_values.insert(SPEED_MULTIPLIER, 0.0);
    assert_walk_speed(&mut g, Some(npc), 0.0);
    g.extra.entry(npc).or_default().actor_values.insert(SPEED_MULTIPLIER, 100.0);

    // Crippled leg multipliers (one leg 0.85x, two legs 0.75x).
    g.extra.entry(player).or_default().av_damage.insert(LEFT_MOBILITY, 100.0);
    assert_walk_speed(&mut g, Some(player), 77.0 * 0.85);
    g.extra.entry(player).or_default().av_damage.insert(RIGHT_MOBILITY, 100.0);
    assert_walk_speed(&mut g, Some(player), 77.0 * 0.75);

    // Heavy body armor speed penalty (0.85x) stacks with leg multiplier.
    g.world.add_item(player, FormId(HEAVY_ARMOR), 1).unwrap();
    g.world.equip(player, FormId(HEAVY_ARMOR)).unwrap();
    assert_walk_speed(&mut g, Some(player), 77.0 * 0.85 * 0.75);
}

#[test]
fn fmove_base_speed_gmst_override_and_negative_clamp() {
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let catalogue = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();

    for (gmst_val, expected) in [(100.0_f32, 100.0_f64), (-25.0_f32, 0.0_f64)] {
        let bytes = build_plugin(Some(gmst_val));
        let plugins = [Plugin::parse(&bytes, "WalkSpeedGmst.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(path).unwrap(), &catalogue, &refs);
        let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
        assert_walk_speed(&mut g, Some(FormId::PLAYER_REF), expected);
    }
}

/// A trip is counted at the player's run now, with made-up settings: fast-travel.md §4.
#[test]
fn the_travel_speed_is_the_run_as_the_player_is_now() {
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let catalogue = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    // The player walks at 50; the other settings are the game's (run 4, holstered 1.1).
    let bytes = build_plugin(Some(50.0));
    let plugins = [Plugin::parse(&bytes, "TravelSpeed.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::load(path).unwrap(), &catalogue, &refs);
    data.weapon_anim_types.extend([(FormId(PISTOL), 3), (FormId(RIFLE), 5)]);
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    let player = FormId::PLAYER_REF;
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} is not {b}");

    near(g.travel_speed(player, true), 220.0);
    // A pistol out: without the holstered share. A rifle out: a tenth less than that.
    g.world.add_item(player, FormId(PISTOL), 1).unwrap();
    g.world.equip(player, FormId(PISTOL)).unwrap();
    near(g.travel_speed(player, true), 220.0);
    g.set_weapon_out(player, true);
    near(g.travel_speed(player, true), 200.0);
    g.world.add_item(player, FormId(RIFLE), 1).unwrap();
    g.world.equip(player, FormId(RIFLE)).unwrap();
    near(g.travel_speed(player, true), 180.0);
    near(g.travel_speed(player, false), 200.0);
    // Heavy armour as well: the two penalties add up (0.75), they do not multiply (0.765).
    g.world.add_item(player, FormId(HEAVY_ARMOR), 1).unwrap();
    g.world.equip(player, FormId(HEAVY_ARMOR)).unwrap();
    near(g.travel_speed(player, true), 150.0);
    g.set_weapon_out(player, false);
    near(g.travel_speed(player, true), 187.0);
    // Speed Mult and a crippled leg multiply it.
    g.extra.entry(player).or_default().actor_values.insert(SPEED_MULTIPLIER, 200.0);
    near(g.travel_speed(player, true), 374.0);
    g.extra.entry(player).or_default().av_damage.insert(LEFT_MOBILITY, 100.0);
    near(g.travel_speed(player, true), 374.0 * 0.85);
}
