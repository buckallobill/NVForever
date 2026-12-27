//! Source forms mods ship with compiled bytes that the compiler must take
//! (failing sources in the Forever-Sunset author's load order, 2026-12-13).

use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::ir::{XExpr, FUNCTION_BLOCK};
use fnv_script::{FunctionTable, Stmt, VarDecl};

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

struct NoForms;
impl Env for NoForms {
    fn form(&self, _: &str) -> Option<FormInfo> {
        None
    }
    fn info(&self, _: u32) -> Option<FormInfo> {
        None
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, l: u32) -> Option<u32> {
        Some(l)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

fn program(src: &str) -> fnv_script::Program {
    let t = table();
    let c = compile(src, &t, &NoForms, None);
    assert!(c.errors().next().is_none(), "{:?}", c.diags);
    c.decode(&t).program
}

#[test]
fn begin_function_function_is_a_function_block() {
    let p = program("scn T\nref rQuest\nint iStageIdx\nBegin Function Function {rQuest, iStageIdx}\nlet iStageIdx := 1\nEnd\n");
    assert_eq!(p.blocks[0].event, FUNCTION_BLOCK);
    assert_eq!(p.blocks[0].params.as_ref().map(Vec::len), Some(2));
}

#[test]
fn an_open_expression_continues_on_lines_that_start_with_plus() {
    let joined = program("scn T\nstring_var s\nint i\nBegin Function { }\nSetFunctionValue (\"a\" + \"-\"\n\t+ $i + \":\"\n\t+ \"b\")\nEnd\n");
    let one = program("scn T\nstring_var s\nint i\nBegin Function { }\nSetFunctionValue (\"a\" + \"-\" + $i + \":\" + \"b\")\nEnd\n");
    assert_eq!(joined.blocks[0].body, one.blocks[0].body);
    assert!(matches!(&joined.blocks[0].body[..], [Stmt::Eval { expr: XExpr::Call { .. } }]));
}

#[test]
fn a_closed_line_does_not_take_a_plus_line() {
    // `+ 1` on its own after a complete line is not a continuation.
    let t = table();
    let c = compile("scn T\nint i\nBegin GameMode\nlet i := (1)\n+ 1\nEnd\n", &t, &NoForms, None);
    assert!(c.errors().next().is_some(), "the stray line is still an error");
}

#[test]
fn parentheses_inside_quotes_do_not_open_a_line() {
    let t = table();
    let c = compile("scn T\nstring_var s\nBegin GameMode\nlet s := \"(\"\n+ \"x\"\nEnd\n", &t, &NoForms, None);
    assert!(c.errors().next().is_some(), "a quoted ( does not make the next line a continuation");
}
