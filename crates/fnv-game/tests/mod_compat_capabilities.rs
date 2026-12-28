//! Synthetic clean-room CI regression gates for mod-compatibility engine capabilities
//! (`docs/handoff/mod-compat-synthetic-audit.md`).
//!
//! Uses only synthetic, made-up plugins, records, and names (no game assets or mod text).
//! Locks in cold-reload save persistence, same-session `take_session`/`put_session` survival,
//! and multi-plugin winning-override generality so regressions fail PR CI without external mods.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, GameSnapshot, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const ITEM_ID: u32 = 0x0000_0901;
const REF_ID: u32 = 0x0000_0910;
const CELL_ID: u32 = 0x0000_0920;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn tes4_with_master(master: &str) -> Vec<u8> {
    let hedr = [&1.34f32.to_le_bytes()[..], &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
    record(b"TES4", 0, 0, &[sub(b"HEDR", hedr), sub(b"MAST", z(master)), sub(b"DATA", vec![0; 8])])
}

fn grp(label: [u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
    [
        b"GRUP".as_slice(),
        &((24 + body.len()) as u32).to_le_bytes(),
        &label,
        &kind.to_le_bytes(),
        &0u64.to_le_bytes(),
        body,
    ]
    .concat()
}

fn build_fixture(with_override: bool) -> Fixture {
    let npcs = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let misc = record(
        b"MISC",
        0,
        ITEM_ID,
        &[
            sub(b"EDID", z("SynthRelicItem")),
            sub(b"FULL", z("Synthetic Relic")),
            sub(b"DATA", [50i32.to_le_bytes().as_slice(), &1.5f32.to_le_bytes()].concat()),
        ],
    );
    let placed_ref = record(
        b"REFR",
        0,
        REF_ID,
        &[
            sub(b"EDID", z("SynthRelicRef")),
            sub(b"NAME", ITEM_ID.to_le_bytes().to_vec()),
            sub(b"DATA", vec![0; 24]),
        ],
    );
    let cell = grp(
        0i32.to_le_bytes(),
        2,
        &grp(
            0i32.to_le_bytes(),
            3,
            &[
                record(b"CELL", 0, CELL_ID, &[sub(b"EDID", z("SynthCell")), sub(b"DATA", vec![1])]),
                grp(CELL_ID.to_le_bytes(), 6, &grp(CELL_ID.to_le_bytes(), 9, &placed_ref)),
            ]
            .concat(),
        ),
    );
    let base_bytes = [tes4(), top(b"NPC_", &npcs), top(b"MISC", &misc), top(b"CELL", &cell)].concat();
    let mut plugins = vec![Plugin::parse(&base_bytes, "SynthBase.esm".into()).unwrap()];

    if with_override {
        let override_misc = record(
            b"MISC",
            0,
            ITEM_ID,
            &[
                sub(b"EDID", z("SynthRelicItem")),
                sub(b"FULL", z("Relique Synthetique")),
                sub(b"DATA", [175i32.to_le_bytes().as_slice(), &2.0f32.to_le_bytes()].concat()),
            ],
        );
        let ov_bytes = [tes4_with_master("SynthBase.esm"), top(b"MISC", &override_misc)].concat();
        plugins.push(Plugin::parse(&ov_bytes, "SynthOverride.esp".into()).unwrap());
    }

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

fn new_game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() })
}

fn cold_reload<'a>(f: &'a Fixture, snap: &GameSnapshot) -> Game<'a> {
    let roundtrip: GameSnapshot = serde_json::from_str(&serde_json::to_string(snap).unwrap()).unwrap();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    fnv_extender::restore(&f.data, world, GameConfig { strict: true, ..GameConfig::default() }, &roundtrip).unwrap()
}

fn q(g: &mut Game<'_>, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default())
        .unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn num(g: &mut Game<'_>, expr: &str) -> f64 {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        other => panic!("{expr}: expected number, got {other:?}"),
    }
}

fn text(g: &mut Game<'_>, expr: &str) -> String {
    match q(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Str(s) => s,
        other => panic!("{expr}: expected string, got {other:?}"),
    }
}

#[test]
fn aux_timer_permanent_survives_cold_reload_while_temp_star_is_excluded() {
    let f = build_fixture(false);
    let mut g = new_game(&f);

    q(&mut g, r#"AuxTimerStart "synth_perm" 30.0 7"#);
    q(&mut g, r#"AuxTimerStart "*synth_temp" 30.0 7"#);
    assert!(num(&mut g, r#"AuxTimerTimeLeft "synth_perm""#) > 25.0);
    assert!(num(&mut g, r#"AuxTimerTimeLeft "*synth_temp""#) > 25.0);

    let snap = g.snapshot();
    let mut reloaded = cold_reload(&f, &snap);
    assert!(
        num(&mut reloaded, r#"AuxTimerTimeLeft "synth_perm""#) > 25.0,
        "permanent AuxTimer must survive cold JSON save/reload"
    );
    assert_eq!(
        num(&mut reloaded, r#"AuxTimerTimeLeft "*synth_temp""#),
        -1.0,
        "temporary * AuxTimer must not persist across cold reload"
    );
}

#[test]
fn extra_misc_stat_survives_cold_reload_without_leaking_to_prior_save() {
    let f = build_fixture(false);
    let mut g = new_game(&f);

    let snap_before = g.snapshot();
    assert_eq!(num(&mut g, r#"GetExtraMiscStat "SynthModStat""#), -1.0);

    q(&mut g, r#"InitExtraMiscStat "SynthModStat""#);
    q(&mut g, r#"ModExtraMiscStat "SynthModStat" 7"#);
    assert_eq!(num(&mut g, r#"GetExtraMiscStat "SynthModStat""#), 7.0);

    let snap_after = g.snapshot();

    let mut restored_after = cold_reload(&f, &snap_after);
    assert_eq!(
        num(&mut restored_after, r#"GetExtraMiscStat "SynthModStat""#),
        7.0,
        "ExtraMiscStat must survive cold reload"
    );

    let mut restored_before = cold_reload(&f, &snap_before);
    assert_eq!(
        num(&mut restored_before, r#"GetExtraMiscStat "SynthModStat""#),
        -1.0,
        "ExtraMiscStat must not leak into an earlier save"
    );
}

#[test]
fn same_session_load_preserves_base_field_overrides_while_cold_load_resets() {
    let f = build_fixture(false);
    let mut g = new_game(&f);

    assert_eq!(num(&mut g, "GetValueAlt SynthRelicItem"), 50.0);
    q(&mut g, "SetValueAlt SynthRelicItem 123");
    assert_eq!(num(&mut g, "GetValueAlt SynthRelicItem"), 123.0);

    let snap = g.snapshot();
    let session = g.take_session();

    // Same-session reload retains base-form field_overrides carried in Session.
    let mut same_session = cold_reload(&f, &snap);
    same_session.put_session(session);
    assert_eq!(
        num(&mut same_session, "GetValueAlt SynthRelicItem"),
        123.0,
        "same-session put_session must preserve base-form SetValueAlt override"
    );

    // Cold reload without Session returns to the plugin record's base value.
    let mut cold = cold_reload(&f, &snap);
    assert_eq!(
        num(&mut cold, "GetValueAlt SynthRelicItem"),
        50.0,
        "cold reload without Session must read plugin base value"
    );
}

#[test]
fn winning_plugin_override_drives_value_and_translated_name_without_recompiling() {
    let base = build_fixture(false);
    let mut g_base = new_game(&base);
    assert_eq!(num(&mut g_base, "GetValueAlt SynthRelicItem"), 50.0);
    assert_eq!(text(&mut g_base, "GetName SynthRelicItem"), "Synthetic Relic");

    let overridden = build_fixture(true);
    let mut g_over = new_game(&overridden);
    assert_eq!(num(&mut g_over, "GetValueAlt SynthRelicItem"), 175.0);
    assert_eq!(text(&mut g_over, "GetName SynthRelicItem"), "Relique Synthetique");
}

#[test]
fn set_persistent_stays_session_only_and_never_leaks_into_cold_reload() {
    let f = build_fixture(false);
    let mut g = new_game(&f);

    assert_eq!(num(&mut g, "SynthRelicRef.IsPersistent"), 0.0);
    q(&mut g, "SynthRelicRef.SetPersistent 1");
    assert_eq!(num(&mut g, "SynthRelicRef.IsPersistent"), 1.0);

    // Per #9128 (`o46e2_setpersistent_reload_7902`), original FNV does not persist
    // SetPersistent across a cold save/reload.
    let snap = g.snapshot();
    let mut cold = cold_reload(&f, &snap);
    assert_eq!(
        num(&mut cold, "SynthRelicRef.IsPersistent"),
        0.0,
        "SetPersistent must not persist across cold reload"
    );
}
