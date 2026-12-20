//! Tests for the xNVSE unary bitwise NOT (`~`) operator across lexing,
//! parsing/precedence, decompilation, NVSEScript translation, and VM evaluation.

use fnv_script::compile::lex::{xtokens, XKind};
use fnv_script::compile::{compile_mod_runtime, compile_runtime, Env, FormInfo};
use fnv_script::decompile::{Decompiler, NoNames};
use fnv_script::ir::{RefIndex, Stmt, VarRef, VarSlot, XExpr, XOp, XUnary};
use fnv_script::table::FunctionTable;
use fnv_script::unit::{Header, ScriptKind, ScriptUnit, UnitOwner, VarDecl, VarType};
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

fn compile_and_run(src: &str, strict: bool) -> (fnv_script::compile::Compiled, MiniHost) {
    let tbl = table();
    let compiled = compile_runtime(src, &tbl, &NoEnv);
    assert_eq!(compiled.errors().count(), 0, "compile errors: {:?}", compiled.errors().collect::<Vec<_>>());
    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    assert!(decoded.report.issues.is_empty(), "decode issues: {:?}", decoded.report.issues);
    let mut host = MiniHost::from_vars(&compiled.variables);
    let opts = RunOpts { strict, ..RunOpts::default() };
    Vm::new(&tbl, &mut host, opts).run(&decoded.program.blocks[0].body).expect("VM run succeeds");
    (compiled, host)
}

fn compile_first_let(expr: &str) -> (XExpr, String) {
    let tbl = table();
    let src = format!(
        "int x\nint a\nint b\narray_var arr\narray_var m\nbegin GameMode\nlet x := {expr}\nend\n"
    );
    let compiled = compile_runtime(&src, &tbl, &NoEnv);
    assert_eq!(compiled.errors().count(), 0, "compile errors for `{expr}`: {:?}", compiled.errors().collect::<Vec<_>>());
    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    let unit = ScriptUnit {
        plugin: String::new(),
        owner: UnitOwner::Script { form: 0 },
        kind: ScriptKind::Object,
        header: Header::default(),
        variables: compiled.variables,
        refs: compiled.refs,
        has_scda: true,
        bytes: compiled.bytes,
        source: None,
    };
    let dec = Decompiler { unit: &unit, table: &tbl, names: &NoNames };
    match &decoded.program.blocks[0].body[0] {
        Stmt::Let { expr: XExpr::Assign { value, .. } } => (value.as_ref().clone(), dec.xexpr(value.as_ref())),
        other => panic!("expected Stmt::Let assignment for `{expr}`, got {other:?}"),
    }
}

#[test]
fn lexer_tokenizes_tilde_as_extender_operator_without_affecting_strings() {
    let toks = xtokens("~0x7FF");
    assert_eq!(toks.len(), 2);
    assert_eq!((toks[0].kind, toks[0].text.as_str()), (XKind::Op, "~"));
    assert_eq!((toks[1].kind, toks[1].text.as_str()), (XKind::Word, "0x7FF"));

    let mask = xtokens("a & ~0x7FF");
    let pairs: Vec<(XKind, &str)> = mask.iter().map(|t| (t.kind, t.text.as_str())).collect();
    assert_eq!(
        pairs,
        [
            (XKind::Word, "a"),
            (XKind::Op, "&"),
            (XKind::Op, "~"),
            (XKind::Word, "0x7FF"),
        ]
    );

    let dbl = xtokens("~~x");
    assert_eq!(
        dbl.iter().map(|t| (t.kind, t.text.as_str())).collect::<Vec<_>>(),
        [(XKind::Op, "~"), (XKind::Op, "~"), (XKind::Word, "x")]
    );

    let quoted = xtokens("\"~0x7FF\"");
    assert_eq!(quoted.len(), 1);
    assert_eq!((quoted[0].kind, quoted[0].text.as_str()), (XKind::Str, "~0x7FF"));
}

#[test]
fn parser_precedence_associativity_and_decompiler_match_c_and_xnvse() {
    // Right-associative unary chaining: ~~x, ~-1, -~1, !~x, ~!x.
    let (e, text) = compile_first_let("~~x");
    assert!(matches!(
        &e,
        XExpr::Unary {
            op: XUnary::BitNot,
            e: inner
        } if matches!(inner.as_ref(), XExpr::Unary { op: XUnary::BitNot, e: leaf } if matches!(leaf.as_ref(), XExpr::Var { .. }))
    ));
    assert_eq!(text, "(~(~x))");

    let (e, text) = compile_first_let("~-1");
    assert!(matches!(
        e,
        XExpr::Unary {
            op: XUnary::BitNot,
            e: ref inner
        } if matches!(**inner, XExpr::Unary { op: XUnary::Neg, .. })
    ));
    assert_eq!(text, "(~(-1))");

    let (e, text) = compile_first_let("-~1");
    assert!(matches!(
        e,
        XExpr::Unary {
            op: XUnary::Neg,
            e: ref inner
        } if matches!(**inner, XExpr::Unary { op: XUnary::BitNot, .. })
    ));
    assert_eq!(text, "(-(~1))");

    let (e, _) = compile_first_let("!~x");
    assert!(matches!(
        e,
        XExpr::Unary { op: XUnary::Not, e: ref inner } if matches!(**inner, XExpr::Unary { op: XUnary::BitNot, .. })
    ));

    let (e, _) = compile_first_let("~!x");
    assert!(matches!(
        e,
        XExpr::Unary { op: XUnary::BitNot, e: ref inner } if matches!(**inner, XExpr::Unary { op: XUnary::Not, .. })
    ));

    // Precedence against binary &, |, +, ==, !=, and postfix [] / ->.
    let (e, text) = compile_first_let("x & ~0x7FF");
    assert!(matches!(
        e,
        XExpr::Binary {
            op: XOp::BitAnd,
            r: ref rhs,
            ..
        } if matches!(**rhs, XExpr::Unary { op: XUnary::BitNot, .. })
    ));
    assert_eq!(text, "(x & (~2047))");

    let (e, _) = compile_first_let("a | ~b");
    assert!(matches!(
        e,
        XExpr::Binary {
            op: XOp::BitOr,
            r: ref rhs,
            ..
        } if matches!(**rhs, XExpr::Unary { op: XUnary::BitNot, .. })
    ));

    let (e, _) = compile_first_let("~a + 1");
    assert!(matches!(
        e,
        XExpr::Binary {
            op: XOp::Add,
            l: ref lhs,
            ..
        } if matches!(**lhs, XExpr::Unary { op: XUnary::BitNot, .. })
    ));

    let (e, _) = compile_first_let("~a == b");
    assert!(matches!(
        e,
        XExpr::Binary {
            op: XOp::Eq,
            l: ref lhs,
            ..
        } if matches!(**lhs, XExpr::Unary { op: XUnary::BitNot, .. })
    ));

    let (e, _) = compile_first_let("~a != b");
    assert!(matches!(
        e,
        XExpr::Binary {
            op: XOp::Ne,
            l: ref lhs,
            ..
        } if matches!(**lhs, XExpr::Unary { op: XUnary::BitNot, .. })
    ));

    let (e, _) = compile_first_let("~arr[0]");
    assert!(matches!(
        e,
        XExpr::Unary {
            op: XUnary::BitNot,
            e: ref inner
        } if matches!(**inner, XExpr::Binary { op: XOp::Subscript, .. })
    ));

    let (e, _) = compile_first_let("~m->k");
    assert!(matches!(
        e,
        XExpr::Unary {
            op: XUnary::BitNot,
            e: ref inner
        } if matches!(**inner, XExpr::Member { .. })
    ));
}

#[test]
fn vm_evaluates_unary_bitwise_not_and_nvsescript_and_arguments() {
    let src = "\
float r0
float r1
float r_m1
float r_7ff
float r_mask
float r_dbl
float r_neg1
float r_neg_not1
float r_frac
float r_neg_frac
float r_hi
float r_bit31
float r_demorgan_l
float r_demorgan_r
float r_arg
float r_nan
int r_bad_str
int r_cmp_eq
int r_cmp_ne
begin GameMode
    let r0 := ~0
    let r1 := ~1
    let r_m1 := ~(-1)
    let r_7ff := ~0x7FF
    let r_mask := 0xFFF & ~0x7FF
    let r_dbl := ~~42
    let r_neg1 := ~-1
    let r_neg_not1 := -~1
    let r_frac := ~3.9
    let r_neg_frac := ~(-3.9)
    let r_hi := 0x40001234 & ~0x7FF
    let r_bit31 := ((LeftShift 1 31) | 0x1234) & ~0x7FF
    let r_demorgan_l := (~12 & ~5)
    let r_demorgan_r := ~(12 | 5)
    let r_arg := GetMaxOf ~0 ~1
    let r_nan := ~(fmod 1 0)
    let r_bad_str := TestExpr (~\"abc\")
    let r_cmp_eq := (~0 == -1)
    let r_cmp_ne := (~0 != 0)
end
";
    let (compiled, host) = compile_and_run(src, true);
    let get = |name: &str| host.locals[&var_index(&compiled, name)].num();

    assert_eq!(get("r0"), -1.0);
    assert_eq!(get("r1"), -2.0);
    assert_eq!(get("r_m1"), 0.0);
    assert_eq!(get("r_7ff"), -2048.0);
    assert_eq!(get("r_mask"), 0x800 as f64);
    assert_eq!(get("r_dbl"), 42.0);
    assert_eq!(get("r_neg1"), 0.0);
    assert_eq!(get("r_neg_not1"), 2.0);
    assert_eq!(get("r_frac"), -4.0);
    assert_eq!(get("r_neg_frac"), 2.0);
    assert_eq!(get("r_hi"), 0x40001000u32 as f64);
    assert_eq!(get("r_bit31"), 0x80001000u32 as f64);
    assert_eq!(get("r_demorgan_l"), get("r_demorgan_r"));
    assert_eq!(get("r_arg"), -1.0);
    assert_eq!(get("r_nan"), -1.0);
    assert_eq!(get("r_bad_str"), 0.0);
    assert_eq!(get("r_cmp_eq"), 1.0);
    assert_eq!(get("r_cmp_ne"), 1.0);

    // Non-strict mode skips a type error on ~"abc" without panicking.
    let (_c2, h2) = compile_and_run("float x\nbegin GameMode\nlet x := ~\"abc\"\nend\n", false);
    assert_eq!(h2.errors.len(), 1);

    // NVSEScript translates `~` cleanly.
    let nvse = "\
name BitNotNvse;
float a;
float b;
GameMode {
    a = ~0x7FF;
    b = 0xFFF & ~0x7FF;
}
";
    let (c_nvse, h_nvse) = compile_and_run(nvse, true);
    assert_eq!(h_nvse.locals[&var_index(&c_nvse, "a")].num(), -2048.0);
    assert_eq!(h_nvse.locals[&var_index(&c_nvse, "b")].num(), 2048.0);
}

#[test]
fn bitmask_loop_with_bitwise_not_compiles_and_executes() {
    let tbl = table();
    // Nested subscript + bitmask (`& ~0x7FF`) inside a loop and assignment expression.
    let src = "\
int iSize
int iIndex
int iKey
array_var aDate
array_var aJSON
array_var aEntry
begin Function {}
    aDate = ar_Construct \"array\"
    aJSON = ar_Construct \"array\"
    aEntry = ar_Construct \"stringmap\"
    aEntry[\"time\"] = 0x12345ABC
    Ar_Append aJSON aEntry
    iSize = Ar_Size aJSON
    iIndex = -1
    while (iIndex += 1) < iSize
        Ar_Append aDate (iKey = ((aJSON[iIndex][\"time\"]) & ~0x7FF))
    loop
end
";
    let compiled = compile_mod_runtime(src, &tbl, &NoEnv);
    assert_eq!(
        compiled.errors().count(),
        0,
        "bitmask loop pattern should compile cleanly, got: {:?}",
        compiled.errors().collect::<Vec<_>>()
    );
    let decoded = fnv_script::decode(&compiled.bytes, &tbl);
    assert!(decoded.report.issues.is_empty(), "decode issues: {:?}", decoded.report.issues);

    let mut host = MiniHost::from_vars(&compiled.variables);
    Vm::new(&tbl, &mut host, RunOpts { strict: true, ..RunOpts::default() })
        .run(&decoded.program.blocks[0].body)
        .expect("VM executes bitmask loop");
    let got_key = host.locals[&var_index(&compiled, "iKey")].num();
    assert_eq!(got_key, (0x12345ABCu32 & !0x7FFu32) as f64);
}
