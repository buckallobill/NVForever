//! Regression tests for parenthesized inline variable declarations followed by
//! comparison, arithmetic, member, or subscript operators (e.g.
//! `If Eval (Short bDone == 0)`), plus negative controls ensuring lambda parameters,
//! dotted remote variables, and genuine `unresolved_remote_variable` errors stay exact.

use fnv_script::compile::lex::{xtokens, XKind};
use fnv_script::compile::parse::inline_decls;
use fnv_script::compile::{compile_mod_runtime, compile_runtime, Env, FormInfo};
use fnv_script::ir::{RefIndex, VarRef, VarSlot};
use fnv_script::table::FunctionTable;
use fnv_script::unit::{VarDecl, VarType};
use fnv_script::vm::{ArgValue, ExtStore, Host, RunOpts, Value, VarKind, Vm, VmError, XVal};
use std::collections::BTreeMap;

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

struct TestEnv;
impl Env for TestEnv {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        if editor_id.eq_ignore_ascii_case("KnownQuest") {
            Some(FormInfo { form: 0x0100_1234, sig: *b"QUST" })
        } else {
            None
        }
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        (form == 0x0100_1234).then_some(FormInfo { form, sig: *b"QUST" })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        (form == 0x0100_1234).then(|| "KnownQuest".to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        self.info(local).map(|i| i.form)
    }
    fn script_vars(&self, form: u32) -> Option<Vec<VarDecl>> {
        (form == 0x0100_1234).then(|| {
            vec![VarDecl { index: 1, name: "ExistingVar".into(), ty: VarType::Int }]
        })
    }
}

#[derive(Default)]
struct MiniHost {
    ext: ExtStore,
    locals: BTreeMap<u16, Value>,
    kinds: BTreeMap<u16, VarKind>,
    fn_ret: Option<XVal>,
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
        panic!("unexpected skipped error in strict VM run: {what}");
    }
    fn set_function_value(&mut self, v: XVal) -> Result<(), String> {
        self.fn_ret = Some(v);
        Ok(())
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

#[test]
fn parenthesized_inline_decl_before_comparison_does_not_emit_unknown_function() {
    let tbl = table();
    // Parenthesized inline declaration before a comparison operator:
    // `If Eval (Short bDone == 0 )` previously left `Short` unstripped and parsed it as `Short(bDone == 0)`.
    let src = "\
int iApplied
Begin ScriptEffectStart
    If Eval (Short bDone == 0 )
        iApplied += 1
        bDone = 1
    EndIf
End
";
    let compiled = compile_mod_runtime(src, &tbl, &TestEnv);
    assert_eq!(compiled.errors().count(), 0, "{:?}", compiled.errors().collect::<Vec<_>>());
    let non_decl: Vec<_> = compiled.diags.iter().filter(|d| d.kind != "variable_added").collect();
    assert!(
        non_decl.is_empty(),
        "expected no unknown_function/non-declaration diagnostics, got {non_decl:?}"
    );
    assert!(
        compiled.variables.iter().any(|v| v.name.eq_ignore_ascii_case("bDone") && v.ty == VarType::Int),
        "expected bDone declared as Int, got {:?}",
        compiled.variables
    );

    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    assert!(decoded.report.issues.is_empty(), "{:?}", decoded.report.issues);

    let mut host = MiniHost::from_vars(&compiled.variables);
    let opts = RunOpts { strict: true, ..RunOpts::default() };
    // First execution: bDone == 0, so branch executes and sets iApplied = 1, bDone = 1.
    Vm::new(&tbl, &mut host, opts).run(&decoded.program.blocks[0].body).unwrap();
    assert_eq!(host.locals[&var_index(&compiled, "iApplied")], Value::Num(1.0));
    assert_eq!(host.locals[&var_index(&compiled, "bDone")], Value::Num(1.0));

    // Second execution: bDone == 1, so branch is skipped and iApplied stays 1.
    Vm::new(&tbl, &mut host, opts).run(&decoded.program.blocks[0].body).unwrap();
    assert_eq!(host.locals[&var_index(&compiled, "iApplied")], Value::Num(1.0));
}

#[test]
fn parenthesized_inline_decl_supports_vanilla_if_arithmetic_subscript_and_call_lines() {
    let tbl = table();
    let src = "\
int iVanilla
int iSum
int iElem
int iCall
array_var aTmp
Begin GameMode
    if (Short bFlag == 0)
        iVanilla = 10
    endif
    let iSum := (int a + 5)
    let aTmp := ar_List 77
    let iElem := (array_var aTmp[0])
    SetFunctionValue (int v == 0)
    let iCall := (int w != 0)
End
";
    let compiled = compile_mod_runtime(src, &tbl, &TestEnv);
    assert_eq!(compiled.errors().count(), 0, "{:?}", compiled.errors().collect::<Vec<_>>());
    let non_decl: Vec<_> = compiled.diags.iter().filter(|d| d.kind != "variable_added").collect();
    assert!(non_decl.is_empty(), "unexpected diagnostics: {non_decl:?}");

    for name in ["bFlag", "a", "v", "w"] {
        assert!(
            compiled.variables.iter().any(|v| v.name.eq_ignore_ascii_case(name)),
            "expected {name} declared in {:?}",
            compiled.variables
        );
    }

    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    let mut host = MiniHost::from_vars(&compiled.variables);
    host.locals.insert(var_index(&compiled, "a"), Value::Num(4.0));
    Vm::new(&tbl, &mut host, RunOpts { strict: true, ..RunOpts::default() })
        .run(&decoded.program.blocks[0].body)
        .unwrap();

    assert_eq!(host.locals[&var_index(&compiled, "iVanilla")], Value::Num(10.0));
    assert_eq!(host.locals[&var_index(&compiled, "iSum")], Value::Num(9.0));
    assert_eq!(host.locals[&var_index(&compiled, "iElem")], Value::Num(77.0));
    assert_eq!(host.locals[&var_index(&compiled, "iCall")], Value::Num(0.0));
    assert_eq!(host.fn_ret, Some(XVal::Num(1.0)));
}

#[test]
fn inline_decl_negative_controls_preserve_lambdas_remote_vars_and_missing_remote_errors() {
    // 1. Lambda parameters `{int a, ref b} => ...` must NOT be stripped.
    let mut lam = xtokens("SetEventHandler \"OnHit\" ({int a, ref b} => a + 1)");
    let decls = inline_decls(&mut lam);
    assert!(decls.is_empty(), "lambda parameters must not be treated as inline decls: {decls:?}");
    assert!(lam.iter().any(|t| t.kind == XKind::Word && t.text == "int"));

    // 2. Dotted remote variable `(int KnownQuest.ExistingVar == 0)` must NOT be treated as a local decl.
    let mut dotted = xtokens("(int KnownQuest.ExistingVar == 0)");
    let dotted_decls = inline_decls(&mut dotted);
    assert!(dotted_decls.is_empty(), "dotted Quest.var must not be treated as local decl: {dotted_decls:?}");

    // 3. Bare type keyword `(Short)` must NOT be stripped.
    let mut bare_type = xtokens("Print (Short)");
    assert!(inline_decls(&mut bare_type).is_empty());

    // 4. Genuine missing remote variable MUST still fail with `unresolved_remote_variable`.
    let tbl = table();
    let missing_remote = "Begin GameMode\nSet KnownQuest.NoSuchVar to 1\nEnd\n";
    let compiled = compile_runtime(missing_remote, &tbl, &TestEnv);
    assert_eq!(
        compiled.errors().next().map(|e| e.kind),
        Some("unresolved_remote_variable"),
        "missing remote variable must keep failing"
    );

    // 5. Known remote variable still compiles cleanly.
    let valid_remote = "Begin GameMode\nSet KnownQuest.ExistingVar to 1\nEnd\n";
    let compiled_ok = compile_runtime(valid_remote, &tbl, &TestEnv);
    assert_eq!(compiled_ok.errors().count(), 0);
}
