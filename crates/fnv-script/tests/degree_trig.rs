//! Tests for OBSE/NVSE degree-mode trigonometric functions (`dSin`, `dCos`,
//! `dTan`, `dASin`, `dACos`, `dATan`, and companion `dATan2`).

use fnv_script::compile::{compile_mod_runtime, compile_runtime, Env, FormInfo};
use fnv_script::ir::{RefIndex, VarRef, VarSlot};
use fnv_script::table::FunctionTable;
use fnv_script::unit::VarDecl;
use fnv_script::vm::{ArgValue, Host, RunOpts, Value, Vm, VmError};
use std::collections::BTreeMap;

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

struct NoEnv;
impl Env for NoEnv {
    fn form(&self, _editor_id: &str) -> Option<FormInfo> {
        None
    }
    fn info(&self, _form: u32) -> Option<FormInfo> {
        None
    }
    fn editor_id(&self, _form: u32) -> Option<String> {
        None
    }
    fn local_form(&self, _local: u32) -> Option<u32> {
        None
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

#[derive(Default)]
struct MiniHost {
    locals: BTreeMap<u16, Value>,
    errors: Vec<String>,
}

impl Host for MiniHost {
    fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
        match var.var {
            VarSlot::Local { index, .. } => Ok(self.locals.get(&index).copied().unwrap_or_default()),
            _ => Ok(Value::ZERO),
        }
    }
    fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
        if let VarSlot::Local { index, .. } = var.var {
            self.locals.insert(index, value);
        }
        Ok(())
    }
    fn ref_value(&mut self, r: RefIndex) -> Result<Value, String> {
        Err(format!("unexpected ref {r:?}"))
    }
    fn call(&mut self, _opcode: u16, _on: Option<Value>, _args: &[ArgValue]) -> Result<Value, String> {
        Ok(Value::ZERO)
    }
    fn skipped(&mut self, what: &VmError) {
        self.errors.push(what.to_string());
    }
}

fn var_index(compiled: &fnv_script::compile::Compiled, name: &str) -> u16 {
    compiled
        .variables
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("missing variable {name}"))
        .index as u16
}

fn compile_and_run(src: &str, mod_runtime: bool, strict: bool) -> (fnv_script::compile::Compiled, MiniHost) {
    let tbl = table();
    let compiled = if mod_runtime {
        compile_mod_runtime(src, &tbl, &NoEnv)
    } else {
        compile_runtime(src, &tbl, &NoEnv)
    };
    assert_eq!(compiled.errors().count(), 0, "compile errors: {:?}", compiled.errors().collect::<Vec<_>>());
    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    assert!(decoded.report.issues.is_empty(), "decode issues: {:?}", decoded.report.issues);
    let mut host = MiniHost::default();
    let opts = RunOpts { strict, ..RunOpts::default() };
    Vm::new(&tbl, &mut host, opts).run(&decoded.program.blocks[0].body).expect("VM run succeeds");
    (compiled, host)
}

fn assert_near(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{label}: expected {expected}, got {actual}"
    );
}

#[test]
fn catalogue_registers_degree_trig_family_without_unknown_warnings() {
    let tbl = table();
    for (name, param_count) in [
        ("dsin", 1),
        ("dcos", 1),
        ("dtan", 1),
        ("dasin", 1),
        ("dacos", 1),
        ("datan", 1),
        ("datan2", 2),
    ] {
        let entry = tbl
            .unnumbered
            .get(name)
            .unwrap_or_else(|| panic!("{name} missing from functions.json unnumbered table"));
        assert_eq!(entry.params.len(), param_count, "{name} parameter count");
    }

    let src = "\
float a
float b
float c
float d
float e
float f
float g
begin Function {}
    let a := dSin 30
    let b := dCos 60
    let c := dTan 45
    let d := dASin 0.5
    let e := dACos 0.5
    let f := dATan 1
    let g := dATan2 1, 1
end
";
    let compiled = compile_mod_runtime(src, &tbl, &NoEnv);
    assert_eq!(compiled.errors().count(), 0);
    let non_decl_diags: Vec<_> = compiled.diags.iter().filter(|d| d.kind != "variable_added").collect();
    assert!(
        non_decl_diags.is_empty(),
        "expected zero non-declaration warnings (no unknown_function), got {non_decl_diags:?}"
    );
}

#[test]
fn degree_trig_evaluates_standard_angles_and_inverse_round_trips() {
    let src = "\
float s0
float s30
float s45
float s60
float s90
float s180
float s270
float sn90
float s360
float c0
float c30
float c45
float c60
float c90
float c180
float c270
float cn90
float c360
float t0
float t30
float t45
float t60
float tn45
float t180
float t360
float as0
float as_half
float as1
float as_neg_half
float as_neg1
float ac1
float ac_half
float ac0
float ac_neg_half
float ac_neg1
float at0
float at1
float at_neg1
float rt_sin
float rt_cos
float rt_tan
float at2_q1
begin GameMode
    let s0 := dSin 0
    let s30 := dSin 30
    let s45 := dSin 45
    let s60 := dSin 60
    let s90 := dSin 90
    let s180 := dSin 180
    let s270 := dSin 270
    let sn90 := dSin -90
    let s360 := dSin 360
    let c0 := dCos 0
    let c30 := dCos 30
    let c45 := dCos 45
    let c60 := dCos 60
    let c90 := dCos 90
    let c180 := dCos 180
    let c270 := dCos 270
    let cn90 := dCos -90
    let c360 := dCos 360
    let t0 := dTan 0
    let t30 := dTan 30
    let t45 := dTan 45
    let t60 := dTan 60
    let tn45 := dTan -45
    let t180 := dTan 180
    let t360 := dTan 360
    let as0 := dASin 0
    let as_half := dASin 0.5
    let as1 := dASin 1
    let as_neg_half := dASin -0.5
    let as_neg1 := dASin -1
    let ac1 := dACos 1
    let ac_half := dACos 0.5
    let ac0 := dACos 0
    let ac_neg_half := dACos -0.5
    let ac_neg1 := dACos -1
    let at0 := dATan 0
    let at1 := dATan 1
    let at_neg1 := dATan -1
    let rt_sin := dASin (dSin 30)
    let rt_cos := dACos (dCos 135)
    let rt_tan := dATan (dTan -45)
    let at2_q1 := dATan2 1, 1
end
";
    let (compiled, host) = compile_and_run(src, false, true);
    let get = |name: &str| host.locals[&var_index(&compiled, name)].num();

    let s2_half = std::f64::consts::FRAC_1_SQRT_2;
    let s3_half = 3.0_f64.sqrt() / 2.0;

    assert_near(get("s0"), 0.0, "dSin(0)");
    assert_near(get("s30"), 0.5, "dSin(30)");
    assert_near(get("s45"), s2_half, "dSin(45)");
    assert_near(get("s60"), s3_half, "dSin(60)");
    assert_near(get("s90"), 1.0, "dSin(90)");
    assert_near(get("s180"), 0.0, "dSin(180)");
    assert_near(get("s270"), -1.0, "dSin(270)");
    assert_near(get("sn90"), -1.0, "dSin(-90)");
    assert_near(get("s360"), 0.0, "dSin(360)");

    assert_near(get("c0"), 1.0, "dCos(0)");
    assert_near(get("c30"), s3_half, "dCos(30)");
    assert_near(get("c45"), s2_half, "dCos(45)");
    assert_near(get("c60"), 0.5, "dCos(60)");
    assert_near(get("c90"), 0.0, "dCos(90)");
    assert_near(get("c180"), -1.0, "dCos(180)");
    assert_near(get("c270"), 0.0, "dCos(270)");
    assert_near(get("cn90"), 0.0, "dCos(-90)");
    assert_near(get("c360"), 1.0, "dCos(360)");

    assert_near(get("t0"), 0.0, "dTan(0)");
    assert_near(get("t30"), 1.0 / 3.0_f64.sqrt(), "dTan(30)");
    assert_near(get("t45"), 1.0, "dTan(45)");
    assert_near(get("t60"), 3.0_f64.sqrt(), "dTan(60)");
    assert_near(get("tn45"), -1.0, "dTan(-45)");
    assert_near(get("t180"), 0.0, "dTan(180)");
    assert_near(get("t360"), 0.0, "dTan(360)");

    assert_near(get("as0"), 0.0, "dASin(0)");
    assert_near(get("as_half"), 30.0, "dASin(0.5)");
    assert_near(get("as1"), 90.0, "dASin(1)");
    assert_near(get("as_neg_half"), -30.0, "dASin(-0.5)");
    assert_near(get("as_neg1"), -90.0, "dASin(-1)");

    assert_near(get("ac1"), 0.0, "dACos(1)");
    assert_near(get("ac_half"), 60.0, "dACos(0.5)");
    assert_near(get("ac0"), 90.0, "dACos(0)");
    assert_near(get("ac_neg_half"), 120.0, "dACos(-0.5)");
    assert_near(get("ac_neg1"), 180.0, "dACos(-1)");

    assert_near(get("at0"), 0.0, "dATan(0)");
    assert_near(get("at1"), 45.0, "dATan(1)");
    assert_near(get("at_neg1"), -45.0, "dATan(-1)");

    assert_near(get("rt_sin"), 30.0, "dASin(dSin(30))");
    assert_near(get("rt_cos"), 135.0, "dACos(dCos(135))");
    assert_near(get("rt_tan"), -45.0, "dATan(dTan(-45))");
    assert_near(get("at2_q1"), 45.0, "dATan2(1, 1)");

    // NVSEScript syntax support.
    let nvse = "\
name DegreeTrigNvse;
float s;
float c;
float a;
GameMode {
    s = dSin(30);
    c = dCos(60);
    a = dASin(0.5);
}
";
    let (c_nvse, h_nvse) = compile_and_run(nvse, false, true);
    assert_near(h_nvse.locals[&var_index(&c_nvse, "s")].num(), 0.5, "NVSEScript dSin(30)");
    assert_near(h_nvse.locals[&var_index(&c_nvse, "c")].num(), 0.5, "NVSEScript dCos(60)");
    assert_near(h_nvse.locals[&var_index(&c_nvse, "a")].num(), 30.0, "NVSEScript dASin(0.5)");
}

#[test]
fn degree_trig_handles_out_of_domain_nan_single_arg_and_type_errors() {
    let src = "\
float oob_as_hi
float oob_as_lo
float oob_ac_hi
float oob_ac_lo
float nan_sin
float nan_cos
float nan_tan
float nan_asin
float nan_acos
float nan_atan
float single_arg
int bad_str
begin GameMode
    let oob_as_hi := dASin 2.0
    let oob_as_lo := dASin -2.0
    let oob_ac_hi := dACos 2.0
    let oob_ac_lo := dACos -2.0
    let nan_sin := dSin (fmod 1 0)
    let nan_cos := dCos (fmod 1 0)
    let nan_tan := dTan (fmod 1 0)
    let nan_asin := dASin (fmod 1 0)
    let nan_acos := dACos (fmod 1 0)
    let nan_atan := dATan (fmod 1 0)
    ; Unlike vanilla `Sin 0.5 1` (= 30 deg), `dSin` is 1-arg and drops surplus 2nd arg.
    let single_arg := dSin 0.5 1
    let bad_str := TestExpr (dSin \"not_a_number\")
end
";
    let (compiled, host) = compile_and_run(src, true, true);
    let get = |name: &str| host.locals[&var_index(&compiled, name)].num();

    for name in [
        "oob_as_hi",
        "oob_as_lo",
        "oob_ac_hi",
        "oob_ac_lo",
        "nan_sin",
        "nan_cos",
        "nan_tan",
        "nan_asin",
        "nan_acos",
        "nan_atan",
    ] {
        assert!(get(name).is_nan(), "{name} should be NaN, got {}", get(name));
    }
    assert_near(get("single_arg"), 0.5_f64.to_radians().sin(), "dSin ignores surplus 2nd arg");
    assert_eq!(get("bad_str"), 0.0);

    // Non-strict mode reports type error on string input without panicking.
    let (_c, h_err) = compile_and_run("float x\nbegin GameMode\nlet x := dCos \"bad\"\nend\n", false, false);
    assert_eq!(h_err.errors.len(), 1);
}

#[test]
fn nested_degree_trig_expressions_compile_and_run() {
    // Nested expression patterns combining dSin, dCos, and dASin.
    let src = "\
float fTime
float fHead
float fPhase
float fAmpl
float fWave
float fPosZ
float fLift
float fCosH
float fSinH
float fRatio
begin Function { fTime, fHead, fPhase, fAmpl, fLift, fRatio }
    let fWave := fTime * 40 + fPhase
    let fHead += fAmpl * (dSin fWave)
    let fWave := fTime * 100 + fPhase
    let fPosZ += fLift + 1.5 * (dSin fWave)
    let fCosH := dCos fHead
    let fSinH := dSin fHead
    if fRatio > 1
        let fRatio := 1
    endif
    if fRatio > 0
        let fAmpl := dASin fRatio
    endif
end
";
    let tbl = table();
    let compiled = compile_mod_runtime(src, &tbl, &NoEnv);
    assert_eq!(compiled.errors().count(), 0);
    let non_decl_diags: Vec<_> = compiled.diags.iter().filter(|d| d.kind != "variable_added").collect();
    assert!(non_decl_diags.is_empty(), "unexpected diagnostics: {non_decl_diags:?}");

    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    assert!(decoded.report.issues.is_empty(), "decode issues: {:?}", decoded.report.issues);

    let mut host = MiniHost::default();
    let set = |h: &mut MiniHost, name: &str, v: f64| {
        h.locals.insert(var_index(&compiled, name), Value::Num(v));
    };
    set(&mut host, "fTime", 0.75);
    set(&mut host, "fHead", 30.0);
    set(&mut host, "fPhase", 0.0);
    set(&mut host, "fAmpl", 10.0);
    set(&mut host, "fLift", 2.0);
    set(&mut host, "fRatio", 0.5);

    Vm::new(&tbl, &mut host, RunOpts { strict: true, ..RunOpts::default() })
        .run(&decoded.program.blocks[0].body)
        .expect("VM executes nested degree trig expressions");

    // fWave1 = 30 -> dSin(30) = 0.5 -> fHead = 30 + 10 * 0.5 = 35
    // fWave2 = 75 -> fPosZ = 2 + 1.5 * dSin(75)
    // fCosH = dCos(35), fSinH = dSin(35), fAmpl = dASin(0.5) = 30
    let get = |name: &str| host.locals[&var_index(&compiled, name)].num();
    assert_near(get("fHead"), 35.0, "fHead");
    assert_near(get("fPosZ"), 2.0 + 1.5 * 75.0_f64.to_radians().sin(), "fPosZ");
    assert_near(get("fCosH"), 35.0_f64.to_radians().cos(), "fCosH");
    assert_near(get("fSinH"), 35.0_f64.to_radians().sin(), "fSinH");
    assert_near(get("fAmpl"), 30.0, "fAmpl");
}
