//! Tests for xNVSE `string_var` character-index and slice assignment
//! (`let s[i] := "x"`, `s[i] = "x"`, `let s[a:b] := "xy"`, compound `+=`).

use fnv_script::compile::{compile_mod_runtime, compile_runtime, Env, FormInfo};
use fnv_script::ir::{RefIndex, VarRef, VarSlot};
use fnv_script::table::FunctionTable;
use fnv_script::unit::{VarDecl, VarType};
use fnv_script::vm::{ArgValue, ExtStore, Host, RunOpts, Value, VarKind, Vm, VmError};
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
    ext: ExtStore,
    locals: BTreeMap<u16, Value>,
    kinds: BTreeMap<u16, VarKind>,
    errors: Vec<String>,
}

impl MiniHost {
    fn from_vars(vars: &[VarDecl]) -> Self {
        let mut h = Self::default();
        for v in vars {
            let kind = match &v.ty {
                VarType::Other(s) if s == "string_var" => VarKind::String,
                VarType::Other(s) if s == "array_var" => VarKind::Array,
                _ => VarKind::Value,
            };
            h.kinds.insert(v.index as u16, kind);
        }
        h
    }
}

impl Host for MiniHost {
    fn var_kind(&mut self, var: &VarRef) -> VarKind {
        match var.var {
            VarSlot::Local { index, .. } => self.kinds.get(&index).copied().unwrap_or(VarKind::Value),
            _ => VarKind::Value,
        }
    }
    fn ext(&mut self) -> Option<&mut ExtStore> {
        Some(&mut self.ext)
    }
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

fn string_var(compiled: &fnv_script::compile::Compiled, host: &MiniHost, name: &str) -> String {
    let idx = var_index(compiled, name);
    let id = host.locals.get(&idx).copied().unwrap_or_default().num() as u32;
    host.ext.text(id).unwrap_or_default().to_string()
}

fn compile_and_run(src: &str, mod_script: bool) -> (fnv_script::compile::Compiled, MiniHost) {
    let tbl = table();
    let compiled = if mod_script {
        compile_mod_runtime(src, &tbl, &NoEnv)
    } else {
        compile_runtime(src, &tbl, &NoEnv)
    };
    assert_eq!(compiled.errors().count(), 0, "compile errors: {:?}", compiled.errors().collect::<Vec<_>>());
    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    assert!(decoded.report.issues.is_empty(), "decode issues: {:?}", decoded.report.issues);
    let mut host = MiniHost::from_vars(&compiled.variables);
    let opts = RunOpts { strict: false, ..RunOpts::default() };
    Vm::new(&tbl, &mut host, opts).run(&decoded.program.blocks[0].body).expect("VM run succeeds");
    (compiled, host)
}

#[test]
fn string_index_assign_basic_negative_delete_splice_and_compound() {
    let src = "\
string_var s1
string_var s2
string_var s3
string_var s4
string_var s5
string_var s6
string_var s7
int iPos
begin GameMode
    let iPos := 1
    let s1 := \"a|bc\"
    let s1[iPos] := \" \"

    let s2 := \"hello\"
    let s2[0] := \"H\"
    let s2[-1] := \"!\"

    let s3 := \"abcd\"
    let s3[1] := \"\"

    let s4 := \"abcd\"
    let s4[1] := \"XYZ\"

    let s5 := \"abcdef\"
    let s5[1:3] := \"XY\"

    let s6 := \"abcdef\"
    let s6[-2:-1] := \"Z\"

    let s7 := \"abc\"
    let s7[1] += \"!\"
end
";
    let (c, h) = compile_and_run(src, false);
    assert!(h.errors.is_empty(), "unexpected VM errors: {:?}", h.errors);
    assert_eq!(string_var(&c, &h, "s1"), "a bc");
    assert_eq!(string_var(&c, &h, "s2"), "Hell!");
    assert_eq!(string_var(&c, &h, "s3"), "acd");
    assert_eq!(string_var(&c, &h, "s4"), "aXYZcd");
    assert_eq!(string_var(&c, &h, "s5"), "aXYef");
    assert_eq!(string_var(&c, &h, "s6"), "abcdZ");
    assert_eq!(string_var(&c, &h, "s7"), "ab!c");
}

#[test]
fn nvsescript_mod_runtime_cursor_and_delete_pattern() {
    // Exercises in-place cursor replacement and single-character deletion via `compile_mod_runtime`.
    let src = "\
begin Function {}
    int iCursorPos = 1
    string_var sSearch = \"abc\"
    string_var sCursor = sSearch
    sv_Insert \"|\" sCursor iCursorPos
    sCursor[iCursorPos] = \" \"
    sSearch[iCursorPos] = \"\"
end
";
    let (c, h) = compile_and_run(src, true);
    assert!(h.errors.is_empty(), "unexpected VM errors: {:?}", h.errors);
    assert_eq!(string_var(&c, &h, "sCursor"), "a bc");
    assert_eq!(string_var(&c, &h, "sSearch"), "ac");
}

#[test]
fn string_index_assign_utf8_and_out_of_bounds_safety() {
    let src = "\
string_var sUtf8
string_var sOob
string_var sEmpty
begin GameMode
    let sUtf8 := \"aéçd\"
    let sUtf8[1] := \"Ω\"

    let sOob := \"abc\"
    let sOob[99] := \"x\"
    let sOob[-99] := \"y\"
    let sOob[10:20] := \"z\"

    let sEmpty[0] := \"x\"
end
";
    let (c, h) = compile_and_run(src, false);
    assert!(h.errors.is_empty(), "unexpected VM errors: {:?}", h.errors);
    assert_eq!(string_var(&c, &h, "sUtf8"), "aΩçd");
    assert_eq!(string_var(&c, &h, "sOob"), "abc");
    assert_eq!(string_var(&c, &h, "sEmpty"), "");
}

#[test]
fn non_string_non_array_subscript_assign_still_errors_and_arrays_unchanged() {
    let src = "\
float f
string_var s
array_var a
int got
begin GameMode
    let f := 5
    let f[0] := 1
    let s := \"abc\"
    let s[0] := 42
    let a := ar_Construct \"array\"
    let a[0] := 99
    let got := a[0]
end
";
    let (c, h) = compile_and_run(src, false);
    assert_eq!(h.errors.len(), 2, "expected 2 type errors, got: {:?}", h.errors);
    assert!(h.errors[0].contains("[] of something that is not an array"), "got: {}", h.errors[0]);
    assert!(h.errors[1].contains("a string variable takes a string"), "got: {}", h.errors[1]);
    assert_eq!(string_var(&c, &h, "s"), "abc");
    let got_idx = var_index(&c, "got");
    assert_eq!(h.locals.get(&got_idx).copied().unwrap_or_default().num(), 99.0);
}
