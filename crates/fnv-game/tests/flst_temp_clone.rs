//! `TempCloneForm` FormList (`FLST`) inheritance and clone isolation across
//! `ListGetCount`, `ListGetNthForm`, `ListGetFormIndex`, `IsRefInList`,
//! `ListAddForm`, `ListRemoveForm`, and `AssignKeyword`.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use std::path::Path;

const ITEM_A: u32 = 0x0000_0F10;
const ITEM_B: u32 = 0x0000_0F11;
const ITEM_C: u32 = 0x0000_0F12;
const ITEM_D: u32 = 0x0000_0F13;
const REFR_A: u32 = 0x0000_0F20;
const CELL_MAIN: u32 = 0x0000_0F21;
const LIST_SRC: u32 = 0x0000_0F30;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fid_bytes(id: u32) -> Vec<u8> {
    id.to_le_bytes().to_vec()
}

fn tes4_with_masters(masters: &[&str]) -> Vec<u8> {
    let mut hedr = Vec::new();
    hedr.extend_from_slice(&1.34f32.to_le_bytes());
    hedr.extend_from_slice(&0u32.to_le_bytes());
    hedr.extend_from_slice(&0x800u32.to_le_bytes());
    let mut subs = vec![sub(b"HEDR", hedr)];
    for m in masters {
        subs.push(sub(b"MAST", z(m)));
        subs.push(sub(b"DATA", vec![0u8; 8]));
    }
    record(b"TES4", 0, 0, &subs)
}

fn fixture(override_members: Option<&[u32]>) -> Fixture {
    let mut misc = Vec::new();
    for (id, edid) in [
        (ITEM_A, "OwnFlstItemA"),
        (ITEM_B, "OwnFlstItemB"),
        (ITEM_C, "OwnFlstItemC"),
        (ITEM_D, "OwnFlstItemD"),
    ] {
        misc.extend(record(b"MISC", 0, id, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid))]));
    }
    let flst_base = record(
        b"FLST",
        0,
        LIST_SRC,
        &[
            sub(b"EDID", z("OwnFlstSource")),
            sub(b"LNAM", fid_bytes(ITEM_A)),
            sub(b"LNAM", fid_bytes(ITEM_B)),
        ],
    );
    let cell = record(b"CELL", 0, CELL_MAIN, &[sub(b"EDID", z("OwnFlstCell")), sub(b"DATA", vec![1])]);
    let refr = record(
        b"REFR",
        0x400,
        REFR_A,
        &[
            sub(b"EDID", z("OwnFlstRefA")),
            sub(b"NAME", fid_bytes(ITEM_A)),
            sub(b"DATA", vec![0u8; 24]),
        ],
    );
    let placed = group(CELL_MAIN.to_le_bytes(), 6, &group(CELL_MAIN.to_le_bytes(), 9, &refr));

    let mut base_bytes = tes4();
    base_bytes.extend(top(b"MISC", &misc));
    base_bytes.extend(top(b"FLST", &flst_base));
    base_bytes.extend(top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, placed].concat()))));

    let mut plugins = vec![Plugin::parse(&base_bytes, "OwnBase.esm".into()).unwrap()];
    if let Some(members) = override_members {
        let mut subs = vec![sub(b"EDID", z("OwnFlstSource"))];
        for &id in members {
            subs.push(sub(b"LNAM", fid_bytes(id)));
        }
        let mut ov_bytes = tes4_with_masters(&["OwnBase.esm"]);
        ov_bytes.extend(top(b"FLST", &record(b"FLST", 0, LIST_SRC, &subs)));
        plugins.push(Plugin::parse(&ov_bytes, "OwnOverride.esp".into()).unwrap());
    }

    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn run(g: &mut Game, body: &str) -> XVal {
    let src = format!("Begin Function {{}}\n{body}\nEnd\n");
    g.run_query(&src, RunCtx::default()).unwrap()
}

fn str_val(v: XVal) -> String {
    match v {
        XVal::Str(s) => s,
        other => panic!("expected XVal::Str, got {other:?}"),
    }
}

#[test]
fn temp_clone_flst_inherits_members_and_isolates_edits() {
    let f = fixture(None);
    let mut g = game(&f);

    let out = str_val(run(
        &mut g,
        r#"
        ref rCl = TempCloneForm OwnFlstSource 0
        int iSrc0 = ListGetCount OwnFlstSource
        int iCl0 = ListGetCount rCl
        int iSame0 = (ListGetNthForm rCl 0) == OwnFlstItemA
        int iSame1 = (ListGetNthForm rCl 1) == OwnFlstItemB
        int iIdxB = ListGetFormIndex rCl OwnFlstItemB
        int iInRef = IsRefInList rCl OwnFlstRefA
        int iAddCl = ListAddForm rCl OwnFlstItemC -2 0
        int iCl1 = ListGetCount rCl
        int iSrc1 = ListGetCount OwnFlstSource
        int iRemCl = ListRemoveForm rCl OwnFlstItemA
        int iCl2 = ListGetCount rCl
        int iSrc2 = ListGetCount OwnFlstSource
        int iAddSrc = ListAddForm OwnFlstSource OwnFlstItemD -2 0
        int iSrc3 = ListGetCount OwnFlstSource
        int iCl3 = ListGetCount rCl
        int iClHasD = ListGetFormIndex rCl OwnFlstItemD
        SetFunctionValue (sv_Construct "%g|%g|%g|%g|%g|%g|%g|%g|%g|%g|%g|%g|%g|%g|%g|%g" iSrc0 iCl0 iSame0 iSame1 iIdxB iInRef iAddCl iCl1 iSrc1 iRemCl iCl2 iSrc2 iAddSrc iSrc3 iCl3 iClHasD)
        "#,
    ));
    assert_eq!(out, "2|2|1|1|1|0|2|3|2|0|2|2|2|3|2|-1");
}

#[test]
fn temp_clone_flst_chained_clone_and_assign_keyword() {
    let f = fixture(None);
    let mut g = game(&f);

    let out = str_val(run(
        &mut g,
        r#"
        ; Pre-clone edit on source carries to clone and chained clone.
        ListAddForm OwnFlstSource OwnFlstItemC -2 0
        ref rCl1 = TempCloneForm OwnFlstSource 0
        ref rCl2 = TempCloneForm rCl1 1
        ListRemoveForm rCl2 OwnFlstItemA
        int iC1 = ListGetCount rCl1
        int iC2 = ListGetCount rCl2
        AssignKeyword rCl2 "w4_clone_kw"
        int iKwA = HasKeyword OwnFlstItemA "w4_clone_kw"
        int iKwB = HasKeyword OwnFlstItemB "w4_clone_kw"
        int iKwC = HasKeyword OwnFlstItemC "w4_clone_kw"
        int iKwD = HasKeyword OwnFlstItemD "w4_clone_kw"
        ; Negative control: non-FLST TempCloneForm is not expanded as a list.
        ref rMiscCl = TempCloneForm OwnFlstItemD 0
        int iMiscCnt = ListGetCount rMiscCl
        SetFunctionValue (sv_Construct "%g|%g|%g|%g|%g|%g|%g" iC1 iC2 iKwA iKwB iKwC iKwD iMiscCnt)
        "#,
    ));
    assert_eq!(out, "3|2|0|1|1|0|0");
}

#[test]
fn temp_clone_flst_inherits_winning_override_members() {
    let f = fixture(Some(&[ITEM_C, ITEM_D, ITEM_B]));
    let mut g = game(&f);

    let out = str_val(run(
        &mut g,
        r#"
        ref rCl = TempCloneForm OwnFlstSource 0
        int iCnt = ListGetCount rCl
        int iM0 = (ListGetNthForm rCl 0) == OwnFlstItemC
        int iM1 = (ListGetNthForm rCl 1) == OwnFlstItemD
        int iNoA = ListGetFormIndex rCl OwnFlstItemA
        SetFunctionValue (sv_Construct "%g|%g|%g|%g" iCnt iM0 iM1 iNoA)
        "#,
    ));
    assert_eq!(out, "3|1|1|-1");
}

#[test]
fn temp_clone_flst_does_not_leak_across_session_reload_and_handles_absent_lists() {
    let f = fixture(None);
    let mut g = game(&f);

    // Clone an FLST and also edit the authored source list in the same session.
    let flst_clone_id = match run(
        &mut g,
        r#"
        ref rCl = TempCloneForm OwnFlstSource 0
        ListAddForm rCl OwnFlstItemC -2 0
        ListAddForm OwnFlstSource OwnFlstItemD -2 0
        SetFunctionValue rCl
        "#,
    ) {
        XVal::Ref(id) => id,
        other => panic!("expected clone ref, got {other:?}"),
    };

    // Transfer session to a fresh Game (same-session reload).
    let session = g.take_session();
    let mut reloaded = game(&f);
    reloaded.put_session(session);

    // Next TempCloneForm allocates the same clone ID, now for a non-FLST MISC form.
    // It must NOT inherit the prior session's cloned FLST members, while authored
    // OwnFlstSource session edits still survive.
    let out = str_val(run(
        &mut reloaded,
        r#"
        ref rReused = TempCloneForm OwnFlstItemA 0
        int iReusedCnt = ListGetCount rReused
        int iReusedIdx = ListGetFormIndex rReused OwnFlstItemA
        int iSrcCnt = ListGetCount OwnFlstSource
        ; Absent / null list controls.
        int iNullCnt = ListGetCount 0
        int iNullIdx = ListGetFormIndex 0 OwnFlstItemA
        ref rNullNth = ListGetNthForm 0 0
        int iNullIn = IsRefInList 0 OwnFlstItemA
        SetFunctionValue (sv_Construct "%i|%g|%g|%g|%g|%g|%i|%g" rReused iReusedCnt iReusedIdx iSrcCnt iNullCnt iNullIdx rNullNth iNullIn)
        "#,
    ));
    let expected = format!("{flst_clone_id:08X}|0|-1|3|0|-1|00000000|-1");
    assert_eq!(out, expected);
}

#[test]
fn flst_revisions_follow_both_maps_and_session_transfer() {
    let f = fixture(Some(&[ITEM_B]));
    let mut g = game(&f);
    let list = fnv_sim::FormId(LIST_SRC);
    assert_eq!(g.form_list_revision(), 0);
    assert!(g.form_list_changes().is_empty());
    run(&mut g, "AddFormToFormList OwnFlstSource OwnFlstItemA");
    let saved = g.form_list_revision();
    assert_ne!(saved, 0);
    run(&mut g, "ListAddForm OwnFlstSource OwnFlstItemC");
    let edited = g.form_list_revision();
    assert_ne!(edited, saved);
    assert_eq!(g.form_list_changes(), [list].into());
    let expected = [ITEM_A, ITEM_B, ITEM_C].map(fnv_sim::FormId);
    assert_eq!(g.form_list_members(list), expected);
    assert_eq!(g.form_list_revision(), edited);
    let session = g.take_session();
    assert_ne!(g.form_list_revision(), edited);
    let mut loaded = game(&f);
    loaded.put_session(session);
    assert_ne!(loaded.form_list_revision(), 0);
    assert_ne!(loaded.form_list_revision(), edited);
    assert_eq!(loaded.form_list_members(list), expected);
    run(&mut loaded, "ListClear OwnFlstSource");
    assert_eq!(loaded.form_list_changes(), [list].into());
    assert!(loaded.form_list_members(list).is_empty());
}
