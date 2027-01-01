//! JIP LN NVSE batch 8 (#1006; docs/spec-notes/jip-records-8.md) on a synthetic plugin:
//! actor base data, actor effects, ingestibles and base effects, weapons, idles, body-part
//! names and limb models, cells and water.

use fnv_extender::traits::*;
use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const NPC: u32 = 0xA00;
const NPC_MULT: u32 = 0xA01;
const CREA: u32 = 0xA02;
const TEMPLATE: u32 = 0xA03;
const MISC: u32 = 0xA04;
const MISC2: u32 = 0xA05;
const FACT: u32 = 0xA06;
const FACT2: u32 = 0xA07;
const FLST: u32 = 0xA08;
const SPEL: u32 = 0xA09;
const SPEL2: u32 = 0xA0A;
const ALCH: u32 = 0xA0B;
const MGEF: u32 = 0xA0C;
const MGEF_SCRIPT: u32 = 0xA0D;
const SCPT: u32 = 0xA0E;
const SCPT2: u32 = 0xA0F;
const ENCH: u32 = 0xA10;
const WEAP: u32 = 0xA11;
const IMOD: u32 = 0xA12;
const IDLE: u32 = 0xA13;
const BPTD: u32 = 0xA14;
const BPTD2: u32 = 0xA15;
const CELL: u32 = 0xA16;
const WATR: u32 = 0xA17;
const WATR2: u32 = 0xA18;
const WEAP_CALC: u32 = 0xA19;
const CONT: u32 = 0xA1A;
const NPC_REF: u32 = 0xA1B;
const BOX_REF: u32 = 0xA1C;
const WRLD: u32 = 0xA1D;
const CLMT: u32 = 0xA1E;
const CLMT2: u32 = 0xA1F;
const SOUN: u32 = 0xA20;
const SOUN2: u32 = 0xA21;
const CREA_REF: u32 = 0xA22;
const AMMO: u32 = 0xA25;
const AMMO2: u32 = 0xA2B;
const AMMO_LIST: u32 = 0xA2C;
const LIST_GUN: u32 = 0xA2D;
const HAIR: u32 = 0xA26;
const SHARED_NPC: u32 = 0xA27;
const LEVELED_NPC: u32 = 0xA28;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn edid(sig: &[u8; 4], fid: u32, name: &str, rest: &[fnv_esm::raw::Subrecord]) -> Vec<u8> {
    record(sig, 0, fid, &[vec![sub(b"EDID", z(name))], rest.to_vec()].concat())
}

/// ACBS [documented: xEdit NPC_/CREA]: flags, fatigue, barter gold, level (or the level
/// mult × 1000), calc min, calc max, speed mult, karma, disposition, template flags.
fn acbs(flags: u32, level: u16, min: u16, max: u16) -> Vec<u8> {
    [u32s(&[flags]), le16(0), le16(0), le16(level), le16(min), le16(max), le16(100), f32b(0.0), le16(0), le16(0)].concat()
}

/// SNAM: faction, rank, three unused bytes.
fn snam(f: u32, rank: i8) -> fnv_esm::raw::Subrecord {
    sub(b"SNAM", [u32s(&[f]), vec![rank as u8, 0, 0, 0]].concat())
}

/// MGEF DATA (72 bytes): flags, the associated item, the archetype; the rest empty.
fn mgef(fid: u32, name: &str, flags: u32, item: u32, archetype: u32) -> Vec<u8> {
    let data = [u32s(&[flags]), f32b(0.0), u32s(&[item]), vec![0xFF; 8], vec![0; 4], vec![0; 4], f32b(1.0), vec![0; 24], vec![0; 8], u32s(&[archetype]), (-1i32).to_le_bytes().to_vec()].concat();
    assert_eq!(data.len(), 72);
    edid(b"MGEF", fid, name, &[sub(b"DATA", data)])
}

/// BPND (84 bytes) of part type `part`, all else empty.
fn bpnd(part: i8) -> fnv_esm::raw::Subrecord {
    let data = [f32b(1.0), vec![0, part as u8, 100, 0xFF, 0, 0], vec![0; 2], vec![0; 72]].concat();
    assert_eq!(data.len(), 84);
    sub(b"BPND", data)
}

/// WATR DNAM: 49 four-byte slots; slot k (trait k + 2) holds k + 2, the three colours
/// (slots 10-12) RGB bytes.
fn watr_dnam() -> Vec<u8> {
    (0..49u8)
        .flat_map(|k| match k {
            10 => vec![10, 20, 30, 0],
            11 => vec![1, 2, 3, 0],
            12 => vec![255, 0, 128, 0],
            7 | 13 => vec![0; 4],
            _ => f32b(f32::from(k) + 2.0),
        })
        .collect()
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [
        edid(b"NPC_", 0x7, "Player", &[sub(b"MODL", z("shared.nif"))]),
        edid(b"NPC_", SHARED_NPC, "SharedNpc", &[sub(b"ACBS", acbs(0, 1, 0, 0)), sub(b"MODL", z("shared.nif"))]),
        // Female (bit 0), level 5, 2-10; a faction rank 2; one actor effect; a death item,
        // a template; a skeleton.
        edid(b"NPC_", NPC, "TestNPC", &[sub(b"ACBS", acbs(1, 5, 2, 10)), snam(FACT, 2), sub(b"SPLO", u32s(&[SPEL])), sub(b"INAM", u32s(&[MISC])), sub(b"TPLT", u32s(&[TEMPLATE])), sub(b"MODL", z("characters\\_male\\skeleton.nif"))]),
        // PC Level Mult (bit 7), mult 0.5.
        edid(b"NPC_", NPC_MULT, "TestNPCMult", &[sub(b"ACBS", acbs(1 << 7, 500, 1, 0))]),
        edid(b"NPC_", TEMPLATE, "TestTemplate", &[sub(b"ACBS", acbs(0, 1, 0, 0))]),
    ]
    .concat();
    let crea = edid(b"CREA", CREA, "TestCreature", &[sub(b"ACBS", acbs(0, 3, 0, 0)), sub(b"PNAM", u32s(&[BPTD])), sub(b"SPLO", u32s(&[SPEL])), sub(b"SPLO", u32s(&[SPEL2])), sub(b"MODL", z("creatures\\gecko\\skeleton.nif"))]);
    let misc = [edid(b"MISC", MISC, "TestDeathItem", &[]), edid(b"MISC", MISC2, "TestDeathItem2", &[])].concat();
    let fact = [edid(b"FACT", FACT, "TestFaction", &[]), edid(b"FACT", FACT2, "TestFaction2", &[])].concat();
    let flst = [edid(b"FLST", FLST, "TestFactionList", &[sub(b"LNAM", u32s(&[FACT2]))]), edid(b"FLST", AMMO_LIST, "TestAmmoList", &[sub(b"LNAM", u32s(&[AMMO])), sub(b"LNAM", u32s(&[AMMO2]))])].concat();
    // SPIT: type, cost, level, flags (TestAbility's bit 4, so a set keeps the record's
    // other bits; TestAbility2's 0).
    let spit = |flags: u8| sub(b"SPIT", [u32s(&[4, 0, 0]), vec![flags, 0, 0, 0]].concat());
    let spel = [edid(b"SPEL", SPEL, "TestAbility", &[spit(16)]), edid(b"SPEL", SPEL2, "TestAbility2", &[spit(0)])].concat();
    // ENIT: value, flags 1 (food), unused, withdrawal SPEL, chance 0.1, sound.
    let alch = edid(b"ALCH", ALCH, "TestChem", &[sub(b"ENIT", [5i32.to_le_bytes().to_vec(), vec![2, 0, 0, 0], u32s(&[SPEL]), f32b(0.1), u32s(&[0])].concat())]);
    let mgefs = [mgef(MGEF, "TestEffect", 1 << 2, 0, 0), mgef(MGEF_SCRIPT, "TestScriptEffect", 0, SCPT, 1)].concat();
    let scpt = [edid(b"SCPT", SCPT, "TestScript", &[]), edid(b"SCPT", SCPT2, "TestScript2", &[])].concat();
    // ENIT: type, charge, cost, flags 1 (bit 0), unused.
    let ench = edid(b"ENCH", ENCH, "TestEnchant", &[sub(b"ENIT", [u32s(&[2, 0, 0]), vec![1, 0, 0, 0]].concat())]);
    // WEAP DATA (15 bytes): value 100, health 100, weight 2.0, base_damage 20, clip 10.
    // WEAP DNAM (204 bytes): animation_type 3 (offset 0), attack_shots_per_sec 2.0 (offset 88),
    // skill 41 / Guns (offset 104). CRDT (16 bytes): critical_damage 30, crit_percent_mult 2.0.
    let calc_data = [100i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), f32b(2.0), 20i16.to_le_bytes().to_vec(), vec![10]].concat();
    let mut calc_dnam = vec![0u8; 204];
    calc_dnam[0..4].copy_from_slice(&3u32.to_le_bytes());
    calc_dnam[88..92].copy_from_slice(&2.0f32.to_le_bytes());
    calc_dnam[104..108].copy_from_slice(&41u32.to_le_bytes());
    let calc_crdt = [30u16.to_le_bytes().to_vec(), vec![0, 0], f32b(2.0), vec![0; 4], u32s(&[0])].concat();
    let weap = [
        edid(b"WEAP", WEAP, "TestGun", &[sub(b"MODL", z("weapons\\gun.nif")), sub(b"VNAM", u32s(&[1]))]),
        edid(b"WEAP", LIST_GUN, "ListGun", &[sub(b"NAM0", u32s(&[AMMO_LIST])), sub(b"DATA", calc_data.clone()), sub(b"DNAM", calc_dnam.clone()), sub(b"CRDT", calc_crdt.clone())]),
        edid(b"WEAP", WEAP_CALC, "CalcGun", &[sub(b"NAM0", u32s(&[AMMO])), sub(b"DATA", calc_data), sub(b"DNAM", calc_dnam), sub(b"CRDT", calc_crdt)]),
    ]
    .concat();
    let cont = edid(b"CONT", CONT, "TestBox", &[sub(b"DATA", [vec![0], f32b(0.0)].concat())]);
    let imod = edid(b"IMOD", IMOD, "TestMod", &[]);
    // IDLE DATA: section, loop 1-3, unused, replay delay, flags, unused.
    let idle = edid(b"IDLE", IDLE, "TestIdle", &[sub(b"DATA", vec![0, 1, 3, 0, 0, 0, 0, 0])]);
    // Two parts: the torso named "Body" with a limb model, the head (by BPNN, no name).
    let shared = |id, name, target| edid(b"BPTD", id, name, &[sub(b"MODL", z("shared.nif")), sub(b"BPTN", z("Joint")), sub(b"BPNT", z(target)), bpnd(5)]);
    let bptd = [
        shared(0x1C, "PlayerParts", "PlayerJoint"),
        shared(0x1D, "OtherParts", "NpcJoint"),
        edid(
            b"BPTD",
            BPTD,
            "TestBodyParts",
            &[sub(b"BPTN", z("Body")), sub(b"BPNN", z("Bip01 Spine")), sub(b"BPNT", z("AimRoot")), bpnd(0), sub(b"NAM1", z("torso_rep.nif")), sub(b"BPNN", z("Bip01 Head")), bpnd(1)],
        ),
        edid(b"BPTD", BPTD2, "TestBodyParts2", &[sub(b"MODL", z("Characters/_Male/Skeleton.NIF")), sub(b"BPTN", z("Torso")), sub(b"BPNN", z("Bip01")), sub(b"BPNT", z("SecondRoot")), bpnd(0)]),
    ]
    .concat();
    // Interior (bit 0) and has water (bit 1); LNAM ambient colour (bit 0); a water and climate.
    let cell = record(
        b"CELL",
        0,
        CELL,
        &[sub(b"EDID", z("TestCell")), sub(b"DATA", vec![0x03]), sub(b"LNAM", u32s(&[1])), sub(b"XCWT", u32s(&[WATR])), sub(b"XCCM", u32s(&[CLMT]))],
    );
    let entry = [le16(1), le16(0), u32s(&[SHARED_NPC]), le16(1), le16(0)].concat();
    let list = edid(b"LVLN", LEVELED_NPC, "SharedList", &[sub(b"LVLD", vec![0]), sub(b"LVLF", vec![0]), sub(b"LVLO", entry)]);
    let placed_refs = [
        edid(b"ACHR", 0xA29, "SharedRef", &[sub(b"NAME", u32s(&[SHARED_NPC])), sub(b"DATA", vec![0; 24])]),
        edid(b"ACHR", 0xA2A, "LeveledRef", &[sub(b"NAME", u32s(&[LEVELED_NPC])), sub(b"DATA", vec![0; 24])]),
        record(b"ACHR", 0, NPC_REF, &[sub(b"EDID", z("TestNpcRef")), sub(b"NAME", u32s(&[NPC])), sub(b"DATA", vec![0; 24])]),
        record(b"REFR", 0, BOX_REF, &[sub(b"EDID", z("TestBoxRef")), sub(b"NAME", u32s(&[CONT])), sub(b"DATA", vec![0; 24])]),
        record(b"ACRE", 0, CREA_REF, &[sub(b"EDID", z("TestCreatureRef")), sub(b"NAME", u32s(&[CREA])), sub(b"DATA", vec![0; 24])]),
    ]
    .concat();
    let cell_children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &placed_refs));
    let clmt = [edid(b"CLMT", CLMT, "TestClimate", &[]), edid(b"CLMT", CLMT2, "TestClimate2", &[])].concat();
    let soun = [edid(b"SOUN", SOUN, "TestSound", &[]), edid(b"SOUN", SOUN2, "TestSound2", &[])].concat();
    let watr = [
        edid(
            b"WATR",
            WATR,
            "TestWater",
            &[sub(b"ANAM", vec![75]), sub(b"FNAM", vec![2]), sub(b"XNAM", u32s(&[SPEL])), sub(b"SNAM", u32s(&[SOUN])), sub(b"DATA", vec![0, 0]), sub(b"DNAM", watr_dnam())],
        ),
        edid(b"WATR", WATR2, "TestWater2", &[sub(b"DATA", vec![0, 0])]),
    ]
    .concat();
    // Worldspace with DATA flags bit 0 (Small World) and bit 1 (Can't Fast Travel) set (#3757).
    let wrld = edid(b"WRLD", WRLD, "TestWorld", &[sub(b"DATA", vec![0x03])]);
    // Guns under its Editor ID only; the others at the masters' FormIDs for codes 14, 20, 44
    // and 75, with Editor IDs that are not the value's name.
    let avif = [
        edid(b"AVIF", 0xA24, "AVSmallGuns", &[sub(b"FULL", z("Guns"))]),
        edid(b"AVIF", 0x44E, "AVTestFourteen", &[sub(b"FULL", z("Test Fourteen"))]),
        edid(b"AVIF", 0x454, "AVTestTwenty", &[sub(b"FULL", z("Test Twenty"))]),
        edid(b"AVIF", 0x4BC, "AVTestFortyFour", &[sub(b"FULL", z("Test Forty-Four"))]),
        edid(b"AVIF", 0x5F9, "AVTestSeventyFive", &[sub(b"FULL", z("Test Seventy-Five"))]),
    ]
    .concat();
    [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"CREA", &crea),
        top(b"CONT", &cont),
        top(b"MISC", &misc),
        top(b"FACT", &fact),
        top(b"FLST", &flst),
        top(b"SPEL", &spel),
        top(b"ALCH", &alch),
        top(b"MGEF", &mgefs),
        top(b"SCPT", &scpt),
        top(b"ENCH", &ench),
        top(b"AVIF", &avif),
        top(b"AMMO", &[edid(b"AMMO", AMMO, "TestAmmo", &[]), edid(b"AMMO", AMMO2, "TestAmmoTwo", &[])].concat()),
        top(b"HAIR", &edid(b"HAIR", HAIR, "TestHair", &[])),
        top(b"WEAP", &weap),
        top(b"IMOD", &imod),
        top(b"IDLE", &idle),
        top(b"LVLN", &list),
        top(b"BPTD", &bptd),
        top(b"CLMT", &clmt),
        top(b"SOUN", &soun),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, cell_children].concat()))),
        top(b"WRLD", &wrld),
        top(b"WATR", &watr),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Jip8.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() })
}

/// The value a query's last line sets.
fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn n(g: &mut Game, expr: &str) -> f64 {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        v => panic!("{expr}: {v:?}"),
    }
}

fn s(g: &mut Game, expr: &str) -> String {
    match q(g, &format!("string_var sOut\nlet sOut := {expr}\nSetFunctionValue sOut")) {
        XVal::Str(s) => s,
        v => panic!("{expr}: {v:?}"),
    }
}

#[test]
fn reference_lookup_distinguishes_exact_matches_from_base_forms() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "ListAddForm TestFactionList TestNPC");
    assert_eq!(n(&mut g, "ListGetFormIndex TestFactionList TestNPC"), 1.0);
    assert_eq!(n(&mut g, "ListGetFormIndex TestFactionList TestNpcRef"), -1.0);
    assert_eq!(n(&mut g, "IsRefInList TestFactionList TestNpcRef"), 1.0);
    q(&mut g, "ListAddForm TestFactionList TestNpcRef");
    assert_eq!(n(&mut g, "IsRefInList TestFactionList TestNpcRef"), 2.0);
    assert_eq!(n(&mut g, "ListRemoveForm TestFactionList TestNPC"), 1.0);
    assert_eq!(n(&mut g, "ListRemoveForm TestFactionList TestNPC"), -1.0);
    assert_eq!(n(&mut g, "ListGetFormIndex TestFactionList TestNpcRef"), 1.0);
    assert_eq!(n(&mut g, "TestBoxRef.GetRefCount"), 1.0);
}

#[test]
fn reference_queries_follow_movement_and_base_name_changes() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "TestNpcRef.GetBaseForm"), f64::from(NPC));
    q(&mut g, r#"TestNpcRef.LNSetName "New name""#);
    assert_eq!(s(&mut g, "GetName TestNPC"), "New name");
    assert_eq!(s(&mut g, "LNGetName TestNpcRef"), "New name");
    assert_eq!(n(&mut g, "TestNpcRef.GetParentCell"), f64::from(CELL));
    assert_eq!(n(&mut g, "TestNpcRef.GetParentWorldspace"), 0.0);
    q(&mut g, "TestNpcRef.SetHair TestHair");
    assert_eq!(n(&mut g, "GetHair TestNPC"), f64::from(HAIR));
    q(&mut g, "TestBoxRef.SetPos X 3\nTestBoxRef.SetPos Z 4");
    assert_eq!(n(&mut g, "TestBoxRef.GetDistance2D TestNpcRef"), 3.0);
    assert_eq!(n(&mut g, "TestBoxRef.GetDistance3D TestNpcRef"), 5.0);
    q(&mut g, "TestBoxRef.MoveToEditorPosition 1");
    assert_eq!(n(&mut g, "TestBoxRef.GetDistance3D TestNpcRef"), 0.0);
}

#[test]
fn actor_base_data() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "TestNpcRef.SetBaseKarma 123");
    assert_eq!(n(&mut g, "GetBaseKarma TestNPC"), 123.0);
    // Death item and template [documented: the pages' `F … baseForm` form].
    assert_eq!(n(&mut g, "GetDeathItem TestNPC"), f64::from(MISC));
    q(&mut g, "SetDeathItem TestDeathItem2 TestNPC");
    assert_eq!(n(&mut g, "GetDeathItem TestNPC"), f64::from(MISC2));
    assert_eq!(n(&mut g, "GetActorTemplate TestNPC"), f64::from(TEMPLATE));
    assert_eq!(n(&mut g, "GetActorTemplate TestCreature"), 0.0);
    // Not an actor: none.
    assert_eq!(n(&mut g, "GetDeathItem TestGun"), 0.0);
    // Leveling data [documented: the table, 0 level or mult, 1 calc min, 2 calc max].
    assert_eq!((n(&mut g, "GetActorLevelingData 0 TestNPC"), n(&mut g, "GetActorLevelingData 1 TestNPC"), n(&mut g, "GetActorLevelingData 2 TestNPC")), (5.0, 2.0, 10.0));
    assert_eq!(n(&mut g, "GetActorLevelingData 0 TestNPCMult"), 0.5);
    q(&mut g, "SetActorLevelingData 0 0.75 TestNPCMult");
    assert_eq!(n(&mut g, "GetActorLevelingData 0 TestNPCMult"), 0.75);
    assert_eq!(g.num_field(FormId(NPC_MULT), "ACBS", "level_or_level_mult_raw"), 750.0);
    q(&mut g, "SetActorLevelingData 1 5 TestNPC");
    assert_eq!(n(&mut g, "GetActorLevelingData 1 TestNPC"), 5.0);
    // Calc max not below calc min [observed: jip8].
    q(&mut g, "SetActorLevelingData 2 0 TestNPC");
    assert_eq!(n(&mut g, "GetActorLevelingData 2 TestNPC"), 5.0);
    assert_eq!(n(&mut g, "GetActorLevelingData 3 TestNPC"), 0.0);
    // Base faction rank, -1 when not a member [documented].
    assert_eq!(n(&mut g, "GetBaseFactionRank TestFaction TestNPC"), 2.0);
    assert_eq!(n(&mut g, "GetBaseFactionRank TestFaction2 TestNPC"), -1.0);
    // Body-part data and skeletons, read by the earlier getters.
    q(&mut g, "SetBodyPartData TestCreature TestBodyParts2");
    assert_eq!(n(&mut g, "GetBodyPartData TestCreature"), f64::from(BPTD2));
    q(&mut g, "SetCRESkeletonModel TestCreature \"creatures\\rat\\skeleton.nif\"");
    assert_eq!(s(&mut g, "GetSkeletonModel TestCreature"), "creatures\\rat\\skeleton.nif");
    q(&mut g, "SetNPCSkeletonModel TestNPC \"characters\\_male\\skeletonalt.nif\"");
    assert_eq!(s(&mut g, "GetSkeletonModel TestNPC"), "characters\\_male\\skeletonalt.nif");
}

#[test]
fn factions_and_combat_actions() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "PlayerREF.GetInFactionList TestFactionList"), 0.0);
    q(&mut g, "PlayerREF.AddToFaction TestFaction2 0");
    assert_eq!(n(&mut g, "PlayerREF.GetInFactionList TestFactionList"), 1.0);
    // The 27 bits [documented: the table]; past them dropped.
    assert_eq!(n(&mut g, "PlayerREF.GetExcludedCombatActions"), 0.0);
    q(&mut g, "PlayerREF.SetExcludedCombatActions 384");
    assert_eq!(n(&mut g, "PlayerREF.GetExcludedCombatActions"), 384.0);
    q(&mut g, "PlayerREF.SetExcludedCombatActions 268435457");
    assert_eq!(n(&mut g, "PlayerREF.GetExcludedCombatActions"), 1.0);
    q(&mut g, "PlayerREF.SetExcludedCombatActions 0");
    assert_eq!(n(&mut g, "PlayerREF.GetExcludedCombatActions"), 0.0);
}

#[test]
fn actor_effects_ingestibles_and_base_effects() {
    let f = fixture();
    let mut g = game(&f);
    // SPLO [documented: GetNumActorEffects, GetNthActorEffect]; the record's last first,
    // an added one at the front [observed: jip8].
    assert_eq!((n(&mut g, "GetNumActorEffects TestCreature"), n(&mut g, "GetNthActorEffect 0 TestCreature"), n(&mut g, "GetNthActorEffect 1 TestCreature")), (2.0, f64::from(SPEL2), f64::from(SPEL)));
    assert_eq!((n(&mut g, "GetNumActorEffects TestNPC"), n(&mut g, "GetNthActorEffect 0 TestNPC")), (1.0, f64::from(SPEL)));
    q(&mut g, "AddBaseEffectListEffect TestAbility2 TestNPC");
    q(&mut g, "AddBaseEffectListEffect TestAbility2 TestNPC");
    assert_eq!((n(&mut g, "GetNumActorEffects TestNPC"), n(&mut g, "GetNthActorEffect 0 TestNPC"), n(&mut g, "GetNthActorEffect 1 TestNPC")), (2.0, f64::from(SPEL2), f64::from(SPEL)));
    q(&mut g, "RemoveBaseEffectListEffect TestAbility TestNPC");
    assert_eq!((n(&mut g, "GetNumActorEffects TestNPC"), n(&mut g, "GetNthActorEffect 0 TestNPC")), (1.0, f64::from(SPEL2)));
    assert_eq!(n(&mut g, "GetNthActorEffect 5 TestNPC"), 0.0);
    // Ingestible ENIT [documented: the pages].
    assert!((n(&mut g, "GetAddictionChance TestChem") - 0.1).abs() < 1e-6);
    q(&mut g, "SetAddictionChance TestChem 0.25");
    assert_eq!(n(&mut g, "GetAddictionChance TestChem"), 0.25);
    // Kept as given [observed: jip8, 50, 1.5, -0.5].
    q(&mut g, "SetAddictionChance TestChem 1.5");
    assert_eq!(n(&mut g, "GetAddictionChance TestChem"), 1.5);
    assert_eq!(n(&mut g, "GetAddictionEffect TestChem"), f64::from(SPEL));
    q(&mut g, "SetAddictionEffect TestChem TestAbility2");
    assert_eq!(n(&mut g, "GetAddictionEffect TestChem"), f64::from(SPEL2));
    // None is ignored [observed: jip8].
    q(&mut g, "SetAddictionEffect TestChem 0");
    assert_eq!(n(&mut g, "GetAddictionEffect TestChem"), f64::from(SPEL2));
    // A script effect's script; not a script effect, none [documented: "script-type"].
    assert_eq!(n(&mut g, "GetBaseEffectScript TestScriptEffect"), f64::from(SCPT));
    q(&mut g, "SetBaseEffectScript TestScriptEffect TestScript2");
    assert_eq!(n(&mut g, "GetBaseEffectScript TestScriptEffect"), f64::from(SCPT2));
    q(&mut g, "SetBaseEffectScript TestEffect TestScript2");
    assert_eq!(n(&mut g, "GetBaseEffectScript TestEffect"), 0.0);
    // Base effect flags, read by GetBaseEffectFlag; 11, not in the table, too [observed:
    // jip8].
    assert_eq!(n(&mut g, "GetBaseEffectFlag TestEffect 2"), 1.0);
    q(&mut g, "SetBaseEffectFlag TestEffect 2 0");
    q(&mut g, "SetBaseEffectFlag TestEffect 0 1");
    q(&mut g, "SetBaseEffectFlag TestEffect 11 1");
    assert_eq!((n(&mut g, "GetBaseEffectFlag TestEffect 2"), n(&mut g, "GetBaseEffectFlag TestEffect 0"), n(&mut g, "GetBaseEffectFlag TestEffect 11")), (0.0, 1.0, 1.0));
    // Effect flags of each kind, read by GetEffectFlag; any bit 0-7 [observed: jip8].
    assert_eq!(n(&mut g, "GetEffectFlag TestChem 1"), 1.0);
    q(&mut g, "SetEffectFlag TestChem 2 1");
    q(&mut g, "SetEffectFlag TestChem 1 0");
    assert_eq!((n(&mut g, "GetEffectFlag TestChem 1"), n(&mut g, "GetEffectFlag TestChem 2")), (0.0, 1.0));
    // An actor effect's SPIT flags and an object effect's ENIT flags are the record's
    // own, and a set keeps their other bits.
    assert_eq!((n(&mut g, "GetEffectFlag TestAbility 4"), n(&mut g, "GetEffectFlag TestAbility 7")), (1.0, 0.0));
    assert_eq!((n(&mut g, "GetEffectFlag TestEnchant 0"), n(&mut g, "GetEffectFlag TestEnchant 2")), (1.0, 0.0));
    q(&mut g, "SetEffectFlag TestAbility 7 1");
    q(&mut g, "SetEffectFlag TestAbility 1 1");
    q(&mut g, "SetEffectFlag TestAbility 8 1");
    assert_eq!((n(&mut g, "GetEffectFlag TestAbility 7"), n(&mut g, "GetEffectFlag TestAbility 1"), n(&mut g, "GetEffectFlag TestAbility 8")), (1.0, 1.0, 0.0));
    assert_eq!(n(&mut g, "GetEffectFlag TestAbility 4"), 1.0);
    q(&mut g, "SetEffectFlag TestEnchant 2 1");
    assert_eq!((n(&mut g, "GetEffectFlag TestEnchant 2"), n(&mut g, "GetEffectFlag TestEnchant 0")), (1.0, 1.0));
}

#[test]
fn sound_playback_filters_source_and_observes_frame_boundaries() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "TestNpcRef.PlaySound3D TestSound");
    g.frame += 1;
    assert_eq!(n(&mut g, "IsSoundPlaying TestSound"), 0.0);
    g.frame += 1;
    assert_eq!(n(&mut g, "IsSoundPlaying TestSound TestNpcRef"), 1.0);
    assert_eq!(n(&mut g, "IsSoundPlaying TestSound TestBoxRef"), 0.0);
    q(&mut g, "StopSound TestSound");
    assert_eq!(n(&mut g, "IsSoundPlaying TestSound"), 1.0);
    g.frame += 1;
    assert_eq!(n(&mut g, "IsSoundPlaying TestSound"), 0.0);
}

#[test]
fn inventory_reference_transfers_only_the_requested_quantity() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "TestNpcRef.AddItem CalcGun 3 1\nTestNpcRef.EquipItem CalcGun 0 1");
    assert_eq!(n(&mut g, "TestNpcRef.GetEquipped CalcGun"), 1.0);
    q(&mut g, "TestNpcRef.UnequipItemAlt CalcGun 1 1");
    assert_eq!(n(&mut g, "TestNpcRef.GetEquipped CalcGun"), 0.0);
    q(&mut g, "array_var a\nref r\nlet a := TestNpcRef.GetInvRefsForItem CalcGun\nlet r := a[0]\nr.RemoveMeIRAlt 2 0 TestBoxRef");
    assert_eq!(n(&mut g, "TestNpcRef.GetItemCount CalcGun"), 1.0);
    assert_eq!(n(&mut g, "TestBoxRef.GetItemCount CalcGun"), 2.0);
}

#[test]
fn recorded_killer_follows_scripted_death() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "TestNpcRef.GetKiller"), 0.0);
    q(&mut g, "TestNpcRef.KillActor PlayerREF");
    assert_eq!(n(&mut g, "TestNpcRef.GetKiller"), f64::from(FormId::PLAYER_REF.0));
}

#[test]
fn mod_ini_settings_round_trip_numbers_and_text() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, r#"SetModINISetting "Test/Main/Value" 3.125"#);
    assert_eq!(n(&mut g, r#"GetModINISetting "Test/main/value""#), 3.125);
    q(&mut g, r#"SetModINISetting "Test/Main/Value" "new value""#);
    assert_eq!(s(&mut g, r#"GetModINISetting "Test/Main/Value""#), "new value");
}

#[test]
fn enable_button_clears_only_selected_bits() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "DisableButton 3\nEnableButton 1");
    assert_eq!(n(&mut g, "IsButtonDisabled 1"), 0.0);
    assert_eq!(n(&mut g, "IsButtonDisabled 2"), 1.0);
}

#[test]
fn disable_trigger_keeps_script_trigger_events_active() {
    let f = fixture();
    let mut g = game(&f);
    q(
        &mut g,
        r#"
        SetOnTriggerDownEventHandler (Begin Function {int iTrig}
            PlayerREF.AuxVarSetFlt "*tr_dn_l" ((PlayerREF.AuxVarGetFlt "*tr_dn_l") + 1)
        End) 1 0
        SetOnTriggerUpEventHandler (Begin Function {int iTrig}
            PlayerREF.AuxVarSetFlt "*tr_up_l" ((PlayerREF.AuxVarGetFlt "*tr_up_l") + 1)
        End) 1 0
        SetOnTriggerDownEventHandler (Begin Function {int iTrig}
            PlayerREF.AuxVarSetFlt "*tr_dn_r" ((PlayerREF.AuxVarGetFlt "*tr_dn_r") + 1)
        End) 1 1
        SetOnTriggerUpEventHandler (Begin Function {int iTrig}
            PlayerREF.AuxVarSetFlt "*tr_up_r" ((PlayerREF.AuxVarGetFlt "*tr_up_r") + 1)
        End) 1 1
        "#,
    );
    let counts = |g: &mut Game| {
        (
            n(g, r#"PlayerREF.AuxVarGetFlt "*tr_dn_l""#) as i32,
            n(g, r#"PlayerREF.AuxVarGetFlt "*tr_up_l""#) as i32,
            n(g, r#"PlayerREF.AuxVarGetFlt "*tr_dn_r""#) as i32,
            n(g, r#"PlayerREF.AuxVarGetFlt "*tr_up_r""#) as i32,
        )
    };

    // 1) Press left trigger while enabled -> fires L down once.
    g.set_pad_triggers(0.9, 0.0);
    assert_eq!(counts(&mut g), (1, 0, 0, 0));

    // 2) Held-disable: disabling physically held L trigger must NOT synthesize fake triggerup.
    q(&mut g, "DisableTrigger 0");
    g.set_pad_triggers(0.9, 0.0);
    assert_eq!(counts(&mut g), (1, 0, 0, 0));

    // 3) Held-enable: re-enabling still-held L trigger must NOT synthesize fake triggerdown.
    q(&mut g, "EnableTrigger 0");
    g.set_pad_triggers(0.9, 0.0);
    assert_eq!(counts(&mut g), (1, 0, 0, 0));

    // 4) While disabled, scripts still register trigger input (GetLeftTrigger and trigger events).
    q(&mut g, "DisableTrigger 0");
    g.set_pad_triggers(0.0, 0.0);
    assert_eq!(counts(&mut g), (1, 1, 0, 0));
    g.set_pad_triggers(0.9, 0.0);
    assert_eq!(counts(&mut g), (2, 1, 0, 0));
    assert!((n(&mut g, "GetLeftTrigger") - 0.9).abs() < 1e-4);
    g.set_pad_triggers(0.0, 0.0);
    assert_eq!(counts(&mut g), (2, 2, 0, 0));
    q(&mut g, "EnableTrigger 0");
    g.set_pad_triggers(0.0, 0.0);
    assert_eq!(counts(&mut g), (2, 2, 0, 0));

    // 5) Right trigger independence: physical edges and script HoldTrigger/ReleaseTrigger
    //    both drive trigger events while disabled.
    q(&mut g, "DisableTrigger 1");
    g.set_pad_triggers(0.0, 0.9);
    g.set_pad_triggers(0.0, 0.0);
    assert_eq!(counts(&mut g), (2, 2, 1, 1));
    q(&mut g, "HoldTrigger 1");
    g.set_pad_triggers(0.0, 0.0);
    assert_eq!(counts(&mut g), (2, 2, 2, 1));
    q(&mut g, "ReleaseTrigger 1");
    g.set_pad_triggers(0.0, 0.0);
    assert_eq!(counts(&mut g), (2, 2, 2, 2));
    q(&mut g, "EnableTrigger 1");

    // 6) Session reset: fresh Game starts with triggers enabled.
    let mut fresh = game(&f);
    q(&mut fresh, "DisableTrigger 0\nDisableTrigger 1");
    assert_eq!(n(&mut fresh, "IsTriggerDisabled 0"), 1.0);
    let mut reloaded = game(&f);
    assert_eq!(n(&mut reloaded, "IsTriggerDisabled 0"), 0.0);
    assert_eq!(n(&mut reloaded, "IsTriggerDisabled 1"), 0.0);
}

#[test]
fn attack_damage_override_reaches_script_calculation() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.ForceAV Guns 50");
    assert_eq!(n(&mut g, "GetCalculatedWeaponDamage CalcGun"), 15.0);
    q(&mut g, "SetAttackDamage 32 CalcGun");
    assert_eq!(n(&mut g, "GetAttackDamage CalcGun"), 32.0);
    assert_eq!(n(&mut g, "GetCalculatedWeaponDamage CalcGun"), 24.0);
    // Authored winning record stays untouched while the simulation effective weapon damage reflects the session override.
    assert_eq!(g.world.forms.item(FormId(WEAP_CALC)).unwrap().weapon_damage, Some(20.0));
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_CALC)), Some(32.0));
    // A fresh session (reload) restores the authored winning record damage.
    let fresh = game(&f);
    assert_eq!(fresh.world.effective_weapon_damage(FormId(WEAP_CALC)), Some(20.0));
}

#[test]
fn attack_damage_override_drives_rearm_combat_style_explosion_clones_and_reload() {
    const FIGHTER_NPC: u32 = 0x0B10;
    const FIGHTER_REF: u32 = 0x0B11;
    const EXPL_TEST: u32 = 0x0B12;
    const PROJ_EXPL: u32 = 0x0B13;
    const WEAP_LOW: u32 = 0x0B14;
    const WEAP_HIGH: u32 = 0x0B15;
    const WEAP_PROJ: u32 = 0x0B16;
    const WEAP_FISTS: u32 = 0x0B17;
    const CELL_SIM: u32 = 0x0B18;

    let make_weap = |fid: u32, name: &str, base_dmg: i16, anim_type: u32, skill: u32, proj: u32| {
        let data = [100i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), f32b(2.0), base_dmg.to_le_bytes().to_vec(), vec![10]].concat();
        let mut dnam = vec![0u8; 204];
        dnam[0..4].copy_from_slice(&anim_type.to_le_bytes());
        dnam[36..40].copy_from_slice(&proj.to_le_bytes());
        dnam[88..92].copy_from_slice(&2.0f32.to_le_bytes());
        dnam[104..108].copy_from_slice(&skill.to_le_bytes());
        edid(b"WEAP", fid, name, &[sub(b"MODL", z("weapons\\test.nif")), sub(b"DATA", data), sub(b"DNAM", dnam)])
    };

    let mut expl_data = vec![0u8; 52];
    expl_data[4..8].copy_from_slice(&40.0f32.to_le_bytes()); // damage = 40
    expl_data[8..12].copy_from_slice(&128.0f32.to_le_bytes()); // radius = 128
    let expl = edid(b"EXPL", EXPL_TEST, "OwnDmgExpl", &[sub(b"DATA", expl_data)]);

    let mut proj_data = vec![0u8; 84];
    proj_data[0..2].copy_from_slice(&0x0002u16.to_le_bytes()); // Explosion flag (bit 1)
    proj_data[2..4].copy_from_slice(&1u16.to_le_bytes()); // Missile
    proj_data[12..16].copy_from_slice(&2000.0f32.to_le_bytes()); // range
    proj_data[36..40].copy_from_slice(&EXPL_TEST.to_le_bytes()); // explosion FormID
    let proj = edid(b"PROJ", PROJ_EXPL, "OwnDmgProj", &[sub(b"DATA", proj_data)]);

    let npcs = [
        edid(b"NPC_", 0x7, "Player", &[sub(b"ACBS", acbs(0, 1, 0, 0))]),
        edid(b"NPC_", FIGHTER_NPC, "OwnDmgFighter", &[sub(b"ACBS", acbs(0, 5, 0, 0))]),
    ]
    .concat();
    let weaps = [
        make_weap(WEAP_LOW, "OwnWeapLow", 10, 3, 41, 0),
        make_weap(WEAP_HIGH, "OwnWeapHigh", 30, 3, 41, 0),
        make_weap(WEAP_PROJ, "OwnWeapProj", 12, 3, 41, PROJ_EXPL),
        make_weap(WEAP_FISTS, "Fists", 5, 0, 45, 0),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL_SIM, &[sub(b"EDID", z("OwnDmgCell")), sub(b"DATA", vec![1])]);
    let refs = [
        record(b"ACHR", 0x400, 0x14, &[sub(b"EDID", z("PlayerREF")), sub(b"NAME", u32s(&[0x7])), sub(b"DATA", vec![0; 24])]),
        record(b"ACHR", 0, FIGHTER_REF, &[sub(b"EDID", z("OwnDmgFighterRef")), sub(b"NAME", u32s(&[FIGHTER_NPC])), sub(b"DATA", vec![0; 24])]),
    ]
    .concat();
    let children = group(CELL_SIM.to_le_bytes(), 6, &group(CELL_SIM.to_le_bytes(), 8, &refs));

    let bytes = [
        tes4(),
        top(b"NPC_", &npcs),
        top(b"EXPL", &expl),
        top(b"PROJ", &proj),
        top(b"WEAP", &weaps),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();

    let plugins = vec![Plugin::parse(&bytes, "OwnAttackDmgSim.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let json: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let functions = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs_tbl = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, functions, &json, &refs_tbl);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs_tbl, SimConfig::default()), GameConfig { strict: true, ..Default::default() });

    let fighter = FormId(FIGHTER_REF);
    g.world.add_item(fighter, FormId(WEAP_LOW), 1).unwrap();
    g.world.add_item(fighter, FormId(WEAP_HIGH), 1).unwrap();

    // 1) Actual AI weapon selection (rearm::best_carried) picks WeapHigh (30 > 10), then switches to WeapLow
    //    after SetAttackDamage 60.9 (integer-truncated to 60 matching script_weapon_stats.rs).
    assert_eq!(g.best_carried(fighter).map(|(w, _, _)| w), Some(FormId(WEAP_HIGH)));
    q(&mut g, "SetAttackDamage 60.9 OwnWeapLow");
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_LOW)), Some(60.0));
    assert_eq!(g.best_carried(fighter).map(|(w, _, _)| w), Some(FormId(WEAP_LOW)));

    // 2) combat_style::bare_hands_dps consumes SetAttackDamage on Fists.
    let dps_before = g.bare_hands_dps(fighter);
    q(&mut g, "SetAttackDamage 25 Fists");
    let dps_after = g.bare_hands_dps(fighter);
    assert!(dps_after > dps_before + 4.0, "bare_hands_dps must rise with Fists SetAttackDamage: {dps_before} -> {dps_after}");

    // 3) Derived projectile/explosion weapon_choice_damage is preserved when overriding base damage.
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_PROJ)), Some(52.0)); // 12 base + 40 explosion
    q(&mut g, "SetAttackDamage 20 OwnWeapProj");
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_PROJ)), Some(60.0)); // 20 base + 40 explosion
    // Even with base damage 0, the projectile explosion weapon remains usable (40.0) in rearm::weapon_rank.
    q(&mut g, "SetAttackDamage 0 OwnWeapProj");
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_PROJ)), Some(40.0));
    assert!(g.weapon_rank(fighter, FormId(WEAP_PROJ), 1.0, true).is_some());

    // 4) Zero damage on a non-projectile weapon disqualifies it from rearm::weapon_rank (!can_hurt).
    q(&mut g, "SetAttackDamage 0 OwnWeapLow");
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_LOW)), Some(0.0));
    assert!(g.weapon_rank(fighter, FormId(WEAP_LOW), 1.0, true).is_none());

    // 5) Per-field clone inheritance: an unrelated weight override on a clone must NOT hide origin's scripted damage.
    let XVal::Ref(clone_raw) = q(
        &mut g,
        r#"
        ref rClone = TempCloneForm OwnWeapLow 0
        SetWeight 1.5 rClone
        SetAttackDamage 45 OwnWeapLow
        SetFunctionValue rClone
        "#,
    ) else {
        panic!("expected clone ref");
    };
    let clone_id = FormId(clone_raw);
    assert_eq!(g.world.effective_weight(clone_id), Some(1.5));
    assert_eq!(g.world.effective_weapon_damage(clone_id), Some(45.0));
    // Overriding damage on the clone itself overrides only the clone.
    g.run_query(
        "Begin Function {}\nref rC = GetSelf\nSetAttackDamage 70 rC\nEnd\n",
        RunCtx { self_ref: Some(clone_id), ..Default::default() },
    )
    .unwrap();
    assert_eq!(g.world.effective_weapon_damage(clone_id), Some(70.0));
    assert_eq!(g.world.effective_weapon_damage(FormId(WEAP_LOW)), Some(45.0));

    // 6) Save/restore (fresh session reload) restores authored winning record damages & AI selection.
    let snap = g.world.snapshot();
    let restored_world = World::restore(&forms, &refs_tbl, &snap).unwrap();
    let mut fresh = fnv_extender::new_game(&data, restored_world, GameConfig { strict: true, ..Default::default() });
    assert_eq!(fresh.world.effective_weapon_damage(FormId(WEAP_LOW)), Some(10.0));
    assert_eq!(fresh.world.effective_weapon_damage(FormId(WEAP_PROJ)), Some(52.0));
    assert_eq!(fresh.best_carried(fighter).map(|(w, _, _)| w), Some(FormId(WEAP_HIGH)));
}

#[test]
fn actor_flags_speed_and_controller_connection() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "TestNpcRef.ActorHasBaseFlag 0"), 1.0);
    assert_eq!(n(&mut g, "ActorHasBaseFlag 32 TestNPC"), 0.0);
    q(&mut g, "TestNpcRef.SetSpeedMult 125");
    assert_eq!(n(&mut g, "TestNpcRef.GetAV SpeedMult"), 125.0);
    g.jip2.told.pad.connected = true;
    assert_eq!(n(&mut g, "GetController"), 1.0);
    g.jip2.told.pad.connected = false;
    assert_eq!(n(&mut g, "GetController"), 0.0);
}

#[test]
fn script_inventory_input_and_motion_queries() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "GetNVSEVersionFull"), 6.49);
    q(&mut g, r#"SetNameEx "Item %.0f" 42 CalcGun"#);
    assert_eq!(s(&mut g, "GetName CalcGun"), "Item 42");
    assert_eq!(n(&mut g, "GetItemValue CalcGun"), 100.0);
    assert_eq!(n(&mut g, "GetItemValue TestChem"), 0.0);
    q(&mut g, "TestBoxRef.AddItem CalcGun 3 1");
    assert_eq!(n(&mut g, "TestBoxRef.GetInventoryObject 0"), f64::from(WEAP_CALC));
    assert_eq!(n(&mut g, "TestBoxRef.GetInventoryObject 1"), 0.0);
    assert_eq!(q(&mut g, "array_var a\nlet a := GetListForms TestFactionList\nSetFunctionValue a[0]"), XVal::Ref(FACT2));
    g.jip2.told.pad.buttons = 3;
    g.jip2.told.pad.held_buttons = 6;
    assert_eq!(n(&mut g, "GetPressedButtons"), 7.0);
    assert_eq!(n(&mut g, "LogicalOr 3 6"), 7.0);
    assert_eq!(n(&mut g, "TestNpcRef.GetActorVelocity"), 0.0);
    g.jip2.velocity.get_mut(&FormId(NPC_REF)).unwrap().1 = [-3.0, 4.0, 0.0];
    assert_eq!(n(&mut g, "TestNpcRef.GetActorVelocity X"), -3.0);
    assert_eq!(n(&mut g, "TestNpcRef.GetActorVelocity"), 5.0);
}

#[test]
fn release_key_removes_only_the_requested_script_hold() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "HoldKey 18\nHoldKey 19\nReleaseKey 18");
    assert!(!g.input.script_held.contains(&18));
    assert!(g.input.script_held.contains(&19));
}

/// The name is the value's own record's, also where the Editor ID is not "AV" + the value's
/// name [observed: FalloutNV.esm AVIF, actor-values.md §6].
#[test]
fn an_actor_value_is_named_by_its_record_whatever_the_editor_id() {
    let f = fixture();
    let mut g = game(&f);
    for (code, name) in [(14, "Test Fourteen"), (20, "Test Twenty"), (44, "Test Forty-Four"), (75, "Test Seventy-Five")] {
        assert_eq!(s(&mut g, &format!("ActorValueToStringC {code}")), name, "code {code}");
    }
    // A value without a record, and a code that is no value.
    assert_eq!(s(&mut g, "ActorValueToStringC 18"), "");
    assert_eq!(s(&mut g, "ActorValueToStringC 77"), "");
}

#[test]
fn actor_value_names_inventory_and_record_overrides() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(s(&mut g, "ActorValueToStringC 41"), "Guns");
    assert_eq!(s(&mut g, "Ar_BadStringIndex"), "");
    q(&mut g, "TestBoxRef.AddItem CalcGun 2 1\nTestBoxRef.AddItem TestAmmo 3 1");
    assert_eq!(n(&mut g, "Ar_Size (TestBoxRef.GetAllItems)"), 2.0);
    assert_eq!(n(&mut g, "Ar_Size (TestBoxRef.GetAllItems 40)"), 1.0);
    q(&mut g, "SetWeaponFlags2 32 CalcGun");
    assert_eq!(n(&mut g, "GetWeaponFlags2 CalcGun"), 32.0);
    q(&mut g, r#"SetClimateSunGlareTexture TestClimate "glare.dds""#);
    assert_eq!(s(&mut g, "GetClimateSunGlareTexture TestClimate"), "glare.dds");
}

#[test]
fn texture_path_and_push_origin() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(s(&mut g, "GetTexturePath CalcGun"), "");
    q(&mut g, r#"SetIconPath "test.dds" CalcGun"#);
    assert_eq!(s(&mut g, "GetTexturePath CalcGun"), "test.dds");
    q(&mut g, "TestNpcRef.SetPos X 10\nTestBoxRef.PushObject 1 2 3 4 TestNpcRef");
    assert_eq!(g.gaps.pushes, [(FormId(BOX_REF), [11.0, 2.0, 3.0], 4.0)]);
}

#[test]
fn quest_item_inventory_and_player_commands() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "SetWeaponNumProjectiles 3 CalcGun");
    assert_eq!(n(&mut g, "GetWeaponNumProjectiles CalcGun"), 3.0);
    q(&mut g, "SetQuestItem 1 CalcGun");
    assert_eq!(n(&mut g, "IsQuestItem CalcGun"), 1.0);
    q(&mut g, "SetQuestItem 0 CalcGun");
    assert_eq!(n(&mut g, "IsQuestItem CalcGun"), 0.0);
    q(&mut g, "TestNpcRef.AddItem CalcGun 3 1\nTestNpcRef.DropAlt CalcGun 2");
    assert_eq!(n(&mut g, "TestNpcRef.GetItemCount CalcGun"), 1.0);
    q(&mut g, "TogglePlayerSneaking 1");
    assert_eq!(n(&mut g, "PlayerREF.IsSneaking"), 1.0);
    q(&mut g, "TogglePlayerSneaking 0");
    assert_eq!(n(&mut g, "PlayerREF.IsSneaking"), 0.0);
}

#[test]
fn reference_map_erases_one_key_then_destroys_the_map() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, r#"TestNpcRef.RefMapArraySetFloat "*pairs" 7
TestBoxRef.RefMapArraySetFloat "*pairs" 8"#);
    assert_eq!(n(&mut g, r#"RefMapArrayGetSize "*pairs""#), 2.0);
    assert_eq!(n(&mut g, r#"TestNpcRef.RefMapArrayErase "*pairs""#), 1.0);
    q(&mut g, r#"RefMapArrayDestroy "*pairs""#);
    assert_eq!(n(&mut g, r#"RefMapArrayGetSize "*pairs""#), 0.0);
}

#[test]
fn weapons() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "GetPlayerCurrentAmmo"), 0.0);
    q(&mut g, "PlayerREF.AddItem CalcGun 1 1\nPlayerREF.AddItem TestAmmo 10 1\nPlayerREF.EquipItem CalcGun 0 1");
    assert_eq!(n(&mut g, "GetPlayerCurrentAmmo"), f64::from(AMMO));
    assert_eq!(n(&mut g, "PlayerREF.GetCurrentAmmo"), f64::from(AMMO));
    assert_eq!(n(&mut g, "GetPlayerCurrentAmmoRounds"), 10.0);
    q(&mut g, "SetPlayerCurrentAmmoRounds 4");
    assert_eq!(n(&mut g, "GetPlayerCurrentAmmoRounds"), 4.0);
    assert_eq!(g.other.set_magazine, Some(4));
    g.player_magazine = Some(3);
    assert_eq!(n(&mut g, "GetPlayerCurrentAmmoRounds"), 3.0);
    assert_eq!(n(&mut g, "GetWeaponAmmo CalcGun"), f64::from(AMMO));
    assert_eq!(n(&mut g, "GetWeaponAmmo TestGun"), 0.0);
    q(&mut g, "SetWeaponReloadAnim 4 CalcGun\nSetWeaponAttackAnimation 32 CalcGun");
    assert_eq!(n(&mut g, "GetWeaponReloadAnim CalcGun"), 4.0);
    assert_eq!(n(&mut g, "GetWeaponAttackAnimation CalcGun"), 9.0);
    // The number the getter answers sets it too, and the grip's 0 is its default (#2272).
    q(&mut g, "SetWeaponAttackAnimation 1 CalcGun\nSetWeaponHandGrip 2 CalcGun");
    assert_eq!((n(&mut g, "GetWeaponAttackAnimation CalcGun"), n(&mut g, "GetWeaponHandGrip CalcGun")), (1.0, 2.0));
    q(&mut g, "SetWeaponAttackAnimation 0 CalcGun\nSetWeaponHandGrip 0 CalcGun");
    assert_eq!((n(&mut g, "GetWeaponAttackAnimation CalcGun"), n(&mut g, "GetWeaponHandGrip CalcGun")), (0.0, 0.0));
    q(&mut g, "SetWeaponAttackAnimation 32 CalcGun\nSetWeaponHandGrip 235 CalcGun");
    assert_eq!((n(&mut g, "GetWeaponAttackAnimation CalcGun"), n(&mut g, "GetWeaponHandGrip CalcGun")), (9.0, 6.0));
    assert_eq!(n(&mut g, "GetWeaponType CalcGun"), 3.0);
    assert_eq!(n(&mut g, "GetWeapType CalcGun"), 3.0);
    q(&mut g, "SetWeaponSkill 42 CalcGun\nSetWeaponRequiredSkill 25 CalcGun");
    assert_eq!(n(&mut g, "GetWeaponSkill CalcGun"), 42.0);
    assert_eq!(n(&mut g, "GetWeaponRequiredSkill CalcGun"), 25.0);
    // VNAM [documented: 0 loud, 1 normal, 2 silent].
    assert_eq!(n(&mut g, "GetWeaponDetectionSoundLevel TestGun"), 1.0);
    q(&mut g, "SetWeaponDetectionSoundLevel TestGun 2");
    assert_eq!(n(&mut g, "GetWeaponDetectionSoundLevel TestGun"), 2.0);
    q(&mut g, "SetWeaponDetectionSoundLevel TestGun 9");
    assert_eq!(n(&mut g, "GetWeaponDetectionSoundLevel TestGun"), 2.0);
    // Mods, read by GetWeaponItemMod and the rest; left out or non-IMOD clears to 0
    // [documented; observed: jip_20_weapon_item_mod_non_imod].
    q(&mut g, "SetWeaponItemMod TestGun 2 TestMod");
    assert_eq!(n(&mut g, "GetWeaponItemMod 2 TestGun"), f64::from(IMOD));
    q(&mut g, "SetWeaponItemMod TestGun 2 TestGun");
    assert_eq!(n(&mut g, "GetWeaponItemMod 2 TestGun"), 0.0, "non-IMOD clears slot to 0");
    q(&mut g, "SetWeaponItemMod TestGun 2 TestMod");
    assert_eq!(n(&mut g, "GetWeaponItemMod 2 TestGun"), f64::from(IMOD));
    q(&mut g, "SetWeaponItemMod TestGun 2");
    assert_eq!(n(&mut g, "GetWeaponItemMod 2 TestGun"), 0.0);
    q(&mut g, "SetWeaponItemModEffect TestGun 3 11");
    q(&mut g, "SetWeaponItemModValue TestGun 3 6.5");
    assert_eq!((n(&mut g, "GetWeaponItemModEffect 3 TestGun"), n(&mut g, "GetWeaponItemModValue1 3 TestGun")), (11.0, 6.5));
    // 0 is ignored, 15 stored [observed: jip8].
    q(&mut g, "SetWeaponItemModEffect TestGun 3 0");
    assert_eq!(n(&mut g, "GetWeaponItemModEffect 3 TestGun"), 11.0);
    q(&mut g, "SetWeaponItemModEffect TestGun 1 15");
    assert_eq!(n(&mut g, "GetWeaponItemModEffect 1 TestGun"), 15.0);
    // WeaponHasModType requires WMI{k} to be populated [observed: w6d6_27].
    assert_eq!(n(&mut g, "WeaponHasModType TestGun 11"), 0.0, "effect without WMI3 returns 0");
    q(&mut g, "SetWeaponItemMod TestGun 3 TestMod");
    assert_eq!(n(&mut g, "WeaponHasModType TestGun 11"), 3.0);
    assert_eq!(n(&mut g, "WeaponHasModType TestGun 3"), 0.0);
    // TempCloneForm WEAPs work with SetWeaponItemMod* and WeaponHasModType [observed: w6d6_27, w6d6_28].
    let clone_slot = match q(
        &mut g,
        "ref rCl\nlet rCl := TempCloneForm TestGun\nSetWeaponItemMod rCl 2 TestMod\nSetWeaponItemModEffect rCl 2 1\nSetWeaponItemModValue rCl 2 25\nSetFunctionValue (WeaponHasModType rCl 1)",
    ) {
        XVal::Num(v) => v,
        other => panic!("expected Num, got {other:?}"),
    };
    assert_eq!(clone_slot, 2.0);
    // On hit, semi-auto delays, models, reload animation; read by the VM's getters.
    q(&mut g, "SetWeaponOnHitSetting TestGun 2");
    assert_eq!(n(&mut g, "GetWeaponOnHitSetting TestGun"), 2.0);
    q(&mut g, "SetWeaponSemiAutoFireDelay TestGun 1 0.5");
    q(&mut g, "SetWeaponSemiAutoFireDelay TestGun 0 0.25");
    assert_eq!((n(&mut g, "GetWeaponSemiAutoFireDelay TestGun 1"), n(&mut g, "GetWeaponSemiAutoFireDelay TestGun 0")), (0.5, 0.25));
    // Raw negative delays store verbatim without clamping [observed: Wave 4
    // jip_22_weapon_semiauto_delay_neg].
    q(&mut g, "SetWeaponSemiAutoFireDelay TestGun 0 -0.5");
    assert_eq!(n(&mut g, "GetWeaponSemiAutoFireDelay TestGun 0"), -0.5);
    q(&mut g, "SetWeaponSemiAutoFireDelay TestGun 0 0.25");
    q(&mut g, "SetWeaponModel TestGun 3 \"weapons\\gun13.nif\"");
    assert_eq!((s(&mut g, "GetWeaponModel TestGun 3"), s(&mut g, "GetWeaponModel TestGun 0")), ("weapons\\gun13.nif".to_string(), "weapons\\gun.nif".to_string()));
    // The renderer is told (weapon-mods.md §8); no first-person model clears the form, as
    // WAP's script files call it.
    let stamp = g.weapon_model_stamp();
    q(&mut g, "SetWeapon1stPersonModel TestGun 0");
    assert_ne!(g.weapon_model_stamp(), stamp);
    let changes = g.weapon_model_changes();
    let c = &changes[&FormId(WEAP)];
    assert_eq!((c.world[3].clone(), c.world[0].clone(), c.first_person[0].clone(), c.first_person[3].clone()), (Some(Some("weapons\\gun13.nif".to_string())), None, Some((None, None)), None));
    assert_eq!(n(&mut g, "GetWeapon1stPersonModel TestGun 0"), 0.0);
    // A model argument that is no form (an empty reference) changes nothing; no model
    // argument clears.
    let set = |g: &mut Game, args: &[XVal]| fnv_extender::nvse::call(g, &RunCtx::default(), "setweapon1stpersonmodel", None, args).unwrap().unwrap();
    set(&mut g, &[XVal::Ref(WEAP), XVal::Num(4.0), XVal::Ref(0)]);
    set(&mut g, &[XVal::Ref(WEAP), XVal::Num(5.0)]);
    let changes = g.weapon_model_changes();
    assert_eq!((changes[&FormId(WEAP)].first_person[4].clone(), changes[&FormId(WEAP)].first_person[5].clone()), (None, Some((None, None))));
    q(&mut g, "SetWeaponModReloadAnim TestGun 8");
    assert_eq!(n(&mut g, "GetWeaponModReloadAnim TestGun"), 8.0);
    // Embedded weapon: the condition actor values 0-6, and the node.
    q(&mut g, "SetEmbeddedWeaponAV TestGun BrainCondition");
    assert_eq!(g.num_field(FormId(WEAP), "DNAM", "embedded_weapon_actor_value"), 6.0);
    q(&mut g, "SetEmbeddedWeaponAV TestGun Luck");
    assert_eq!(g.num_field(FormId(WEAP), "DNAM", "embedded_weapon_actor_value"), 6.0);
    q(&mut g, "SetEmbeddedWeaponNode TestGun \"ProjectileNode_R\"");
}

#[test]
fn body_part_vats_target_reserves_player_data_on_shared_skeleton() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(s(&mut g, "PlayerREF.GetBodyPartVATSTarget 5"), "PlayerJoint");
    assert_eq!(s(&mut g, "SharedRef.GetBodyPartVATSTarget 5"), "NpcJoint");
}

#[test]
fn body_part_vats_target_resolves_leveled_npc_only_for_actors() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(s(&mut g, "LeveledRef.GetBodyPartVATSTarget 5"), "NpcJoint");
    assert_eq!(s(&mut g, "TestBoxRef.GetBodyPartVATSTarget 5"), "");
}

#[test]
fn body_part_vats_target_uses_actor_and_target_node() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(s(&mut g, "TestCreatureRef.GetBodyPartVATSTarget 0"), "AimRoot");
    assert_eq!(s(&mut g, "TestCreatureRef.GetBodyPartVATSTarget 1"), "");
    assert_eq!(s(&mut g, "TestCreatureRef.GetBodyPartVATSTarget 256"), "");
    assert_eq!(s(&mut g, "TestCreatureRef.GetBodyPartVATSTarget -1"), "");
    assert_eq!(s(&mut g, "TestBoxRef.GetBodyPartVATSTarget 0"), "");
    assert_eq!(s(&mut g, "TestNpcRef.GetBodyPartVATSTarget 0"), "SecondRoot");
    q(&mut g, "SetBodyPartData TestCreature TestBodyParts2");
    assert_eq!(s(&mut g, "TestCreatureRef.GetBodyPartVATSTarget 0"), "SecondRoot");
}

#[test]
fn idles_and_body_parts() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!((n(&mut g, "GetIdleLoopTimes TestIdle 0"), n(&mut g, "GetIdleLoopTimes TestIdle 1")), (1.0, 3.0));
    q(&mut g, "SetIdleLoopTimes TestIdle 2 4");
    assert_eq!((n(&mut g, "GetIdleLoopTimes TestIdle 0"), n(&mut g, "GetIdleLoopTimes TestIdle 1")), (2.0, 4.0));
    // The min a u8, the max not below it [observed: jip8, 300 2 reads 255 255].
    q(&mut g, "SetIdleLoopTimes TestIdle 300 2");
    assert_eq!((n(&mut g, "GetIdleLoopTimes TestIdle 0"), n(&mut g, "GetIdleLoopTimes TestIdle 1")), (255.0, 255.0));
    // The torso's limb model; the head has none; no brain part.
    assert_eq!(s(&mut g, "GetBodyPartReplacementModel TestBodyParts 0"), "torso_rep.nif");
    assert_eq!(s(&mut g, "GetBodyPartReplacementModel TestBodyParts 1"), "");
    q(&mut g, "SetBodyPartReplacementModel TestBodyParts 1 \"head_rep.nif\"");
    assert_eq!(s(&mut g, "GetBodyPartReplacementModel TestBodyParts 1"), "head_rep.nif");
    q(&mut g, "SetBodyPartReplacementModel TestBodyParts 13 \"brain.nif\"");
    assert_eq!(s(&mut g, "GetBodyPartReplacementModel TestBodyParts 13"), "");
    // Names, read by GetBodyPartName [documented: SetBodyPartName's example].
    assert_eq!(s(&mut g, "GetBodyPartName TestBodyParts 0"), "Body");
    q(&mut g, "SetBodyPartName TestBodyParts 0 \"Chassis\"");
    assert_eq!(s(&mut g, "GetBodyPartName TestBodyParts 0"), "Chassis");
    assert_eq!(s(&mut g, "GetBodyPartName TestBodyParts2 0"), "Torso");
}

/// #9476: a creature's struck part is named from its own body-part data (BPTN), by the
/// hit location; a part named only by its node, an NPC and no location give none.
#[test]
fn a_creatures_struck_part_is_named_from_its_body_part_data() {
    let f = fixture();
    let g = game(&f);
    let crea = FormId(CREA_REF);
    assert_eq!(g.creature_body_part_data(crea), Some(FormId(BPTD)));
    assert_eq!(g.creature_part_name(crea, 0).as_deref(), Some("Body"));
    assert_eq!(g.creature_part_name(crea, 1), None, "the head part has a node but no name");
    assert_eq!(g.creature_part_name(crea, 13), None, "no brain part");
    assert_eq!(g.creature_part_name(crea, -1), None);
    assert_eq!(g.creature_part_name(FormId(NPC_REF), 0), None, "an NPC's parts are its race's");
}

#[test]
fn cells_and_water() {
    let f = fixture();
    let mut g = game(&f);
    // DATA 0-7, LNAM 8-16, read by GetCellFlag [documented: the tables].
    assert_eq!((n(&mut g, "GetCellFlag TestCell 0"), n(&mut g, "GetCellFlag TestCell 1"), n(&mut g, "GetCellFlag TestCell 8"), n(&mut g, "GetCellFlag TestCell 9")), (1.0, 1.0, 1.0, 0.0));
    assert_eq!((n(&mut g, "GetCellFlag TestCell -1"), n(&mut g, "GetCellFlag TestCell 17")), (0.0, 0.0));
    q(&mut g, "SetCellFlag TestCell 1 0");
    q(&mut g, "SetCellFlag TestCell 5 1");
    q(&mut g, "SetCellFlag TestCell 16 1");
    q(&mut g, "SetCellFlag TestCell 4 1");
    assert_eq!(n(&mut g, "GetCellFlag TestCell 4"), 1.0);
    assert_eq!((n(&mut g, "GetCellFlag TestCell 1"), n(&mut g, "GetCellFlag TestCell 5"), n(&mut g, "GetCellFlag TestCell 16")), (0.0, 1.0, 1.0));
    // Non-CELL records (WRLD with DATA bits 0-1 set, FLST with LNAM, null form) must not leak
    // their own DATA/LNAM bits through GetCellFlag, while GetWorldspaceFlag still reads WRLD (#3757).
    assert_eq!((n(&mut g, "GetWorldspaceFlag TestWorld 0"), n(&mut g, "GetWorldspaceFlag TestWorld 1")), (1.0, 1.0));
    assert_eq!((n(&mut g, "GetCellFlag TestWorld 0"), n(&mut g, "GetCellFlag TestWorld 1")), (0.0, 0.0));
    q(&mut g, "SetWorldspaceFlag TestWorld 5 1");
    assert_eq!(n(&mut g, "GetWorldspaceFlag TestWorld 5"), 1.0);
    assert_eq!(n(&mut g, "GetCellFlag TestWorld 5"), 0.0);
    // SetCellFlag also ignores a WRLD and must not mutate its flags.
    q(&mut g, "SetCellFlag TestWorld 0 0");
    assert_eq!(n(&mut g, "GetWorldspaceFlag TestWorld 0"), 1.0);
    assert_eq!(n(&mut g, "GetCellFlag TestFactionList 8"), 0.0);
    assert_eq!(n(&mut g, "GetCellFlag 0 0"), 0.0);
    // Water form and effect, read by GetCellWaterForm and GetWaterFormEffect.
    // Wrong-type forms and explicit null 0 are no-ops; omitted arg clears [observed: w6d2_14, w6d2p2_50].
    assert_eq!(n(&mut g, "GetCellWaterForm TestCell"), f64::from(WATR));
    q(&mut g, "SetCellWaterForm TestCell TestWater2");
    assert_eq!(n(&mut g, "GetCellWaterForm TestCell"), f64::from(WATR2));
    q(&mut g, "SetCellWaterForm TestCell TestChem\nSetCellWaterForm TestCell 0");
    assert_eq!(n(&mut g, "GetCellWaterForm TestCell"), f64::from(WATR2));
    q(&mut g, "SetCellWaterForm TestCell");
    assert_eq!(n(&mut g, "GetCellWaterForm TestCell"), 0.0);
    assert_eq!(n(&mut g, "GetWaterFormEffect TestWater"), f64::from(SPEL));
    q(&mut g, "SetWaterFormEffect TestWater TestAbility2");
    assert_eq!(n(&mut g, "GetWaterFormEffect TestWater"), f64::from(SPEL2));
    q(&mut g, "SetWaterFormEffect TestWater TestChem\nSetWaterFormEffect TestWater 0");
    assert_eq!(n(&mut g, "GetWaterFormEffect TestWater"), f64::from(SPEL2));
    q(&mut g, "SetWaterFormEffect TestWater");
    assert_eq!(n(&mut g, "GetWaterFormEffect TestWater"), 0.0);
    // Cell climate (SetCellClimate) and water sound (SetWaterSound): valid set, wrong-type
    // replacement no-op, explicit null 0 no-op, omitted arg clear, and wrong target no-op
    // [observed: w6d2_14, w6d2_15, w6d2p2_50].
    assert_eq!(n(&mut g, "GetCellClimate TestCell"), f64::from(CLMT));
    q(&mut g, "SetCellClimate TestCell TestClimate2");
    assert_eq!(n(&mut g, "GetCellClimate TestCell"), f64::from(CLMT2));
    q(&mut g, "SetCellClimate TestCell TestChem\nSetCellClimate TestCell 0\nSetCellClimate TestWater TestClimate");
    assert_eq!(n(&mut g, "GetCellClimate TestCell"), f64::from(CLMT2));
    assert_eq!(n(&mut g, "GetCellClimate TestWater"), 0.0);
    q(&mut g, "SetCellClimate TestCell");
    assert_eq!(n(&mut g, "GetCellClimate TestCell"), 0.0);
    assert_eq!(n(&mut g, "GetWaterSound TestWater"), f64::from(SOUN));
    q(&mut g, "SetWaterSound TestWater TestSound2");
    assert_eq!(n(&mut g, "GetWaterSound TestWater"), f64::from(SOUN2));
    q(&mut g, "SetWaterSound TestWater TestChem\nSetWaterSound TestWater 0\nSetWaterSound TestCell TestSound");
    assert_eq!(n(&mut g, "GetWaterSound TestWater"), f64::from(SOUN2));
    assert_eq!(n(&mut g, "GetWaterSound TestCell"), 0.0);
    q(&mut g, "SetWaterSound TestWater");
    assert_eq!(n(&mut g, "GetWaterSound TestWater"), 0.0);
    // Water traits [documented: the table].
    assert_eq!((n(&mut g, "GetWaterTrait TestWater 0"), n(&mut g, "GetWaterTrait TestWater 1")), (75.0, 2.0));
    assert_eq!((n(&mut g, "GetWaterTrait TestWater 6"), n(&mut g, "GetWaterTrait TestWater 41"), n(&mut g, "GetWaterTrait TestWater 50")), (6.0, 41.0, 50.0));
    assert_eq!((n(&mut g, "GetWaterTrait TestWater 12"), n(&mut g, "GetWaterTrait TestWater 14")), (10_020_030.0, 255_000_128.0));
    assert_eq!((n(&mut g, "GetWaterTrait TestWater 9"), n(&mut g, "GetWaterTrait TestWater 51")), (0.0, 0.0));
}

#[test]
fn calculated_weapon_damage_and_dps_resolve_inv_and_world_refs() {
    let f = fixture();
    let mut g = game(&f);

    // Stewie plugin gate promoted to 970 (#3184); higher versions (#3193) remain held.
    assert_eq!(n(&mut g, "GetPluginVersion \"lStewieAl's Tweaks\""), 975.0);

    // Player: Guns 50 (factor 0.75), CritChance 10 (0.10 * 30 * 2.0 = 6.0 crit contrib).
    // NPC: Guns 100 (factor 1.0), CritChance 0.
    q(&mut g, "PlayerREF.ForceAV Guns 50\nPlayerREF.ForceAV CritChance 10\nTestNpcRef.ForceAV Guns 100\nTestNpcRef.ForceAV CritChance 0");

    // Base-form call uses player's stats (20 * 0.75 = 15, DPS = (15 + 6) * 2 = 42).
    assert!((n(&mut g, "GetCalculatedWeaponDamage CalcGun") - 15.0).abs() < 1e-6);
    assert!((n(&mut g, "GetCalculatedWeaponDPS CalcGun") - 42.0).abs() < 1e-6);

    // Put CalcGun into player, NPC, and non-actor container inventories.
    q(&mut g, "PlayerREF.AddItem CalcGun 1 1\nTestNpcRef.AddItem CalcGun 1 1\nTestBoxRef.AddItem CalcGun 1 1");

    // Inventory reference in player's inventory (the PipBoyUITweaks calling pattern:
    // `rWeap.GetCalculatedWeaponDamage` with 0 args).
    let inv_dmg = |g: &mut Game, holder: &str, fn_name: &str| -> f64 {
        let script = format!("array_var a\nref r\nlet a := {holder}.GetInvRefsForItem CalcGun\nlet r := a[0]\nSetFunctionValue (r.{fn_name})");
        match q(g, &script) {
            XVal::Num(x) => x,
            v => panic!("{holder} {fn_name}: {v:?}"),
        }
    };
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 15.0).abs() < 1e-6);
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDPS") - 42.0).abs() < 1e-6);

    // Inventory reference in an NPC uses the owning NPC's stats (20 * 1.0 = 20, DPS = 40).
    assert!((inv_dmg(&mut g, "TestNpcRef", "GetCalculatedWeaponDamage") - 20.0).abs() < 1e-6);
    assert!((inv_dmg(&mut g, "TestNpcRef", "GetCalculatedWeaponDPS") - 40.0).abs() < 1e-6);

    // Inventory reference in a non-actor container falls back to player's stats.
    assert!((inv_dmg(&mut g, "TestBoxRef", "GetCalculatedWeaponDamage") - 15.0).abs() < 1e-6);
    assert!((inv_dmg(&mut g, "TestBoxRef", "GetCalculatedWeaponDPS") - 42.0).abs() < 1e-6);

    // Attach weapon mods: slot 1 Increase Weapon Damage (+10), slot 2 Increase Rate of Fire (+0.25).
    q(
        &mut g,
        "SetWeaponItemModEffect CalcGun 1 1\nSetWeaponItemModValue CalcGun 1 10\nSetWeaponItemModEffect CalcGun 2 8\nSetWeaponItemModValue CalcGun 2 0.25",
    );
    q(&mut g, "array_var a\nref r\nlet a := PlayerREF.GetInvRefsForItem CalcGun\nlet r := a[0]\nr.SetWeaponRefModFlags 1");
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 22.5).abs() < 1e-6);
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDPS") - 57.0).abs() < 1e-6);

    q(&mut g, "array_var a\nref r\nlet a := PlayerREF.GetInvRefsForItem CalcGun\nlet r := a[0]\nr.SetWeaponRefModFlags 3");
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 22.5).abs() < 1e-6);
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDPS") - 71.25).abs() < 1e-6);

    // Condition scaling below 75% (0.5 -> factor = 1 - 0.25 * 0.67 = 0.8325 -> 30 * 0.8325 * 0.75 = 18.73125).
    q(&mut g, "array_var a\nref r\nlet a := PlayerREF.GetInvRefsForItem CalcGun\nlet r := a[0]\nr.SetItemRefCurrentHealth 0.5 1");
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 18.73125).abs() < 1e-5);

    // SetConditionDamagePenalty overrides the slope (1.0 -> factor = 0.75 -> 30 * 0.75 * 0.75 = 16.875).
    q(&mut g, "SetConditionDamagePenalty 1.0");
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 16.875).abs() < 1e-5);

    // Stewie's bNoWeaponConditionDamagePenalty restores full damage regardless of condition.
    g.tweaks.no_condition_damage_penalty = true;
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 22.5).abs() < 1e-5);
    g.tweaks.no_condition_damage_penalty = false;
    q(&mut g, "SetConditionDamagePenalty 0.67");

    // Stewie's bRemoveWeaponDamageBuffer drops the threshold from 75% to 100%.
    q(&mut g, "array_var a\nref r\nlet a := PlayerREF.GetInvRefsForItem CalcGun\nlet r := a[0]\nr.SetItemRefCurrentHealth 0.8 1");
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - 22.5).abs() < 1e-5);
    g.tweaks.no_condition_damage_buffer = true;
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDamage") - (30.0 * (1.0 - 0.2 * 0.67) * 0.75)).abs() < 1e-4);
    g.tweaks.no_condition_damage_buffer = false;

    // Stewie's crit_damage_scale scales the critical contribution in GetCalculatedWeaponDPS.
    g.tweaks.crit_damage_scale = 2.0;
    assert!((inv_dmg(&mut g, "PlayerREF", "GetCalculatedWeaponDPS") - ((22.5 + 12.0) * 2.5)).abs() < 1e-5);

    // Actor calling with 0 args uses the equipped weapon's condition and attached mods.
    q(&mut g, "PlayerREF.EquipItem CalcGun 0 1");
    assert!((n(&mut g, "PlayerREF.GetCalculatedWeaponDamage") - 22.5).abs() < 1e-5);
    assert!((n(&mut g, "PlayerREF.GetCalculatedWeaponDPS") - 86.25).abs() < 1e-5);
    g.tweaks.crit_damage_scale = 1.0;

    // Dropped world reference preserves RefState.extra condition and mods and uses player's stats.
    g.world
        .inventory_mut(FormId::PLAYER_REF)
        .unwrap()
        .add_extra(FormId(WEAP_CALC), 1, fnv_sim::inventory::Extra { condition: Some(0.5), mods: 1, ..Default::default() });
    let dropped = g
        .world
        .drop_item_at(FormId::PLAYER_REF, FormId(WEAP_CALC), 1, fnv_sim::inventory::Pick::row(Some(0.5), 1))
        .unwrap()[0];
    let drop_dmg = g
        .run_query("Begin Function { }\nSetFunctionValue (GetCalculatedWeaponDamage)\nEnd\n", RunCtx { self_ref: Some(dropped), ..Default::default() })
        .unwrap();
    match drop_dmg {
        XVal::Num(x) => assert!((x - 18.73125).abs() < 1e-5, "dropped weapon damage: {x}"),
        v => panic!("dropped weapon damage: {v:?}"),
    }
    let drop_dps = g
        .run_query("Begin Function { }\nSetFunctionValue (GetCalculatedWeaponDPS)\nEnd\n", RunCtx { self_ref: Some(dropped), ..Default::default() })
        .unwrap();
    match drop_dps {
        XVal::Num(x) => assert!((x - ((18.73125 + 6.0) * 2.0)).abs() < 1e-4, "dropped weapon dps: {x}"),
        v => panic!("dropped weapon dps: {v:?}"),
    }
}

/// Script-set models are the session's: a load starts from the records again (`Game::restore`
/// builds a new game), and the Script Runner's `gr_` files set them again after it
/// (ext-script-runner.md; weapon-mods.md §8).
#[test]
fn a_load_drops_the_models_scripts_set() {
    let f = fixture();
    let mut g = game(&f);
    let empty = g.weapon_model_stamp();
    q(&mut g, r#"SetWeaponModel TestGun 0 "weapons\other.nif"
SetWeapon1stPersonModel TestGun 0"#);
    assert_eq!(g.weapon_model_changes().len(), 1);
    let snapshot = g.snapshot();
    let back = fnv_extender::restore(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() }, &snapshot).unwrap();
    assert!(back.weapon_model_changes().is_empty());
    assert_eq!(back.weapon_model_stamp(), empty);
}

#[test]
fn set_equipped_weapon_mod_flags_ignores_out_of_range_values() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.AddItem TestGun 1 1\nPlayerREF.EquipItem TestGun 0 1");
    q(&mut g, "PlayerREF.SetEquippedWeaponModFlags 5");
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponModFlags"), 5.0);
    // Out-of-range values (15, -1) leave existing flags untouched [observed: w6d6p2_29_set_mod_flags_edges].
    q(&mut g, "PlayerREF.SetEquippedWeaponModFlags 15");
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponModFlags"), 5.0);
    q(&mut g, "PlayerREF.SetEquippedWeaponModFlags -1");
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponModFlags"), 5.0);
    q(&mut g, "PlayerREF.SetEquippedWeaponModFlags 7");
    assert_eq!(n(&mut g, "PlayerREF.GetEquippedWeaponModFlags"), 7.0);
}

#[test]
fn registry_item_fields_lists_and_interpolation() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "SetWeaponAmmo TestAmmo TestGun\nSetWeaponRequiredStrength 6 TestGun");
    assert_eq!(n(&mut g, "GetWeaponAmmo TestGun"), f64::from(AMMO));
    assert_eq!(n(&mut g, "GetWeaponRequiredStrength TestGun"), 6.0);
    q(&mut g, "SetHairColor 197121 TestNPC");
    assert_eq!(n(&mut g, "GetHairColor 0 TestNPC"), 197121.0);
    assert!(n(&mut g, "ListGetCount TestFactionList") > 0.0);
    q(&mut g, "ListClear TestFactionList");
    assert_eq!(n(&mut g, "ListGetCount TestFactionList"), 0.0);
    assert_eq!(n(&mut g, "Lerp 10 30 0.25"), 15.0);
    assert_eq!(n(&mut g, "Lerp 10 30 1.5"), 40.0);
}

#[test]
fn map_iteration_ini_sections_and_air_time() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, r#"TestNpcRef.RefMapArraySetFloat "*values" 7"#);
    let first = r#"array_var a
let a := RefMapArrayGetFirst "*values"
SetFunctionValue a[1]"#;
    assert_eq!(q(&mut g, first), XVal::Num(7.0));
    assert_eq!(n(&mut g, r#"Ar_Size (RefMapArrayGetNext "*values")"#), -1.0);
    assert_eq!(q(&mut g, first), XVal::Num(7.0));
    q(&mut g, r#"SetModINISetting "Test/Main/Value" 3.125"#);
    assert_eq!(q(&mut g, r#"array_var a
let a := GetINISection "Main" "Test" 1
SetFunctionValue a["Value"]"#), XVal::Num(3.125));
    g.gaps.air_times.insert(FormId(NPC_REF), 1.25);
    assert_eq!(n(&mut g, "TestNpcRef.GetFallTimeElapsed"), 1.25);
    q(&mut g, r#"SetClimateNightSkyModel TestClimate "night.nif""#);
    assert_eq!(s(&mut g, "GetClimateNightSkyModel TestClimate"), "night.nif");
}

#[test]
fn platform_plugin_axes_and_actor_queries() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "GetIsLAA"), 1.0);
    assert_eq!(s(&mut g, "GetModName 0"), "Jip8");
    assert_eq!(s(&mut g, "GetModName 0 1"), "Jip8.esm");
    assert_eq!(s(&mut g, "GetModName 7"), "");
    assert!((n(&mut g, "ftan 45") - 1.0).abs() < 1e-6);
    g.jip2.told.pad.sticks = [0.0, 0.0, -0.5, 0.75];
    assert_eq!(n(&mut g, "GetRightStickX"), -0.5);
    assert_eq!(n(&mut g, "GetRightStickY"), 0.75);
    assert_eq!(n(&mut g, "TestNpcRef.GetMerchantContainer"), 0.0);
    assert_eq!(n(&mut g, "TestNpcRef.IsAttacking"), 0.0);
    assert_eq!(n(&mut g, "GetNPCHeight TestNPC"), 1.0);
    q(&mut g, "SetWeaponMinSpread 0.25 CalcGun");
    assert_eq!(n(&mut g, "GetWeaponMinSpread CalcGun"), 0.25);
}

#[test]
fn reference_map_types_keys_and_list_removal() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, r#"TestNpcRef.RefMapArraySetFloat "*prices" 3"#);
    assert_eq!(n(&mut g, r#"TestNpcRef.RefMapArrayGetType "*prices""#), 1.0);
    assert_eq!(n(&mut g, r#"Ar_Size (RefMapArrayGetKeys "*prices")"#), 1.0);
    assert_eq!(n(&mut g, r#"TestNpcRef.RefMapArrayGetRef "*prices""#), 0.0);
    q(&mut g, "ListAddForm TestFactionList CalcGun");
    assert_eq!(n(&mut g, "RemoveFormFromFormList TestFactionList CalcGun"), 1.0);
    assert_eq!(n(&mut g, "RemoveFormFromFormList TestFactionList CalcGun"), -1.0);
}

#[test]
fn typed_map_values_inventory_selection_and_local_data() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, r#"TestNpcRef.RefMapArraySetFloat "*values" 7.5
TestBoxRef.RefMapArraySetRef "*values" TestNpcRef"#);
    assert_eq!(n(&mut g, r#"TestNpcRef.RefMapArrayGetFloat "*values""#), 7.5);
    assert_eq!(n(&mut g, r#"TestBoxRef.RefMapArrayGetRef "*values""#), f64::from(NPC_REF));
    assert_eq!(n(&mut g, r#"TestBoxRef.RefMapArrayGetType "*values""#), 2.0);
    q(&mut g, "ListAddForm TestFactionList CalcGun");
    assert_eq!(n(&mut g, "TestNpcRef.PickFromList TestFactionList"), 0.0);
    q(&mut g, "TestNpcRef.AddItem CalcGun 1 1");
    assert_eq!(n(&mut g, "TestNpcRef.PickFromList TestFactionList"), f64::from(WEAP_CALC));
    q(&mut g, r#"SetModLocalData "Price" 3"#);
    assert_eq!(n(&mut g, r#"RemoveModLocalData "price""#), 1.0);
    assert_eq!(n(&mut g, r#"RemoveModLocalData "Price""#), 0.0);
    assert_eq!(n(&mut g, "IsMusicPlaying"), 0.0);
    g.gaps.music_any = true;
    assert_eq!(n(&mut g, "IsMusicPlaying"), 2.0);
}

#[test]
fn list_replacement_loaded_forms_and_default_objects() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "ListReplaceForm TestFactionList TestFaction TestFaction2"), 0.0);
    assert_eq!(n(&mut g, "ListReplaceNthForm TestFactionList TestFaction2 0"), f64::from(FACT));
    q(&mut g, "GetLoadedType TestFactionList 40 0");
    assert!(n(&mut g, "ListGetFormIndex TestFactionList CalcGun") >= 0.0);
    assert_eq!(n(&mut g, "ListGetFormIndex TestFactionList TestFaction2"), -1.0);
    q(&mut g, "SetNthDefaultForm 2 TestAmmo");
    assert_eq!(n(&mut g, "GetNthDefaultForm 2"), f64::from(AMMO));
    assert_eq!(n(&mut g, "GetNthDefaultForm 3"), 0.0);
}

#[test]
fn inventory_drop_and_script_hotkeys() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "TestNpcRef.AddItem CalcGun 3 1\narray_var a\nref r\nlet a := TestNpcRef.GetInvRefsForItem CalcGun\nlet r := a[0]\nr.DropMeAlt 1");
    assert_eq!(n(&mut g, "TestNpcRef.GetItemCount CalcGun"), 2.0);
    q(&mut g, "PlayerREF.AddItem CalcGun 1 1\nSetHotkey 2 CalcGun");
    assert_eq!(n(&mut g, "GetHotkeyItem 2"), f64::from(WEAP_CALC));
    assert_eq!(n(&mut g, "ar_Size (SaveHotkeys)"), 8.0);
    q(&mut g, "ClearHotkey 2");
    assert_eq!(n(&mut g, "GetHotkeyItem 2"), 0.0);
}

#[test]
fn script_requests_and_map_strings() {
    use fnv_game::ext_state::nvse_jip13::PhysRequest;
    use fnv_extender::traits::*;
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.SetActorVelocity Z 300");
    assert!(g.console_requests.is_empty());
    assert_eq!(g.take_phys_requests(), [PhysRequest::ActorVelocity { r: FormId::PLAYER_REF, velocity: [None, None, Some(300.0)] }]);
    q(&mut g, "Con_ToggleMenus");
    assert!(g.ui.camera.menus_hidden);
    q(&mut g, "Con_ToggleMenus");
    assert!(!g.ui.camera.menus_hidden);
    q(&mut g, r#"TestNpcRef.RefMapArraySetString "*labels" "example""#);
    assert_eq!(s(&mut g, r#"TestNpcRef.RefMapArrayGetString "*labels""#), "example");
    assert!((n(&mut g, "fsin 90") - 1.0).abs() < 1e-6);
    assert!((n(&mut g, "fcos 180") + 1.0).abs() < 1e-6);
    q(&mut g, "SetNPCHeight 1.25 TestNPC");
    assert_eq!(n(&mut g, "GetNPCHeight TestNPC"), 1.25);
    assert_eq!(n(&mut g, "GetIsItem CalcGun"), 1.0);
    assert_eq!(n(&mut g, "IsArmorAddon CalcGun"), 0.0);
}

/// The ammo functions name the type the player selected, not the first of the weapon's list
/// that is carried (`Game::player_loaded`, told by the engine's combat).
#[test]
fn the_current_ammo_is_the_one_the_player_selected() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.AddItem ListGun 1 1\nPlayerREF.AddItem TestAmmo 10 1\nPlayerREF.AddItem TestAmmoTwo 5 1\nPlayerREF.EquipItem ListGun 0 1");
    let read = |g: &mut Game| (n(g, "GetPlayerCurrentAmmo"), n(g, "PlayerREF.GetCurrentAmmo"));
    let (one, two) = (f64::from(AMMO), f64::from(AMMO2));
    assert_eq!(read(&mut g), (one, one), "nothing told: the first carried");
    g.player_loaded = Some((FormId(LIST_GUN), FormId(AMMO2)));
    assert_eq!(read(&mut g), (two, two), "the one selected");
    // What is told of another weapon, or of an ammo this one does not fire, is not this one's.
    for stale in [(FormId(WEAP_CALC), FormId(AMMO2)), (FormId(LIST_GUN), FormId(FLST))] {
        g.player_loaded = Some(stale);
        assert_eq!(read(&mut g), (one, one), "{stale:?}");
    }
}
