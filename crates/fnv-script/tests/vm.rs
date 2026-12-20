//! The interpreter on hand-built programs and hand-built bytecode (no game data):
//! expressions, If chains with stray markers, Set, Return, calls through the host, the
//! step budget, and unknown opcodes in strict and lenient runs.

use fnv_script::ir::*;
use fnv_script::table::FunctionTable;
use fnv_script::vm::{literal, to_int_storage, ArgValue, Exit, Host, RunOpts, Value, Vm, VmError};
use std::collections::BTreeMap;

fn table() -> FunctionTable {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    FunctionTable::load(&p).expect("functions.json loads")
}

const DISABLE: u16 = 0x1022;
const GET_STAGE: u16 = 0x103A;
const SET_STAGE: u16 = 0x1039;

#[derive(Default)]
struct TestHost {
    locals: BTreeMap<u16, Value>,
    remote: BTreeMap<(u16, u16), Value>,
    globals: BTreeMap<u16, Value>,
    refs: Vec<u32>,
    calls: Vec<(u16, Option<Value>, Vec<ArgValue>)>,
    skipped: Vec<String>,
    /// SetStage recurses into the host this many times (to test the budget).
    recurse: bool,
    /// A call of this opcode ends the run as `Return` does (a call on an empty
    /// reference in the game host).
    stops: Option<u16>,
    stop: bool,
    /// A call of this opcode asks the block to wait (JIP's ScriptWait) four cycles.
    waits_on: Option<u16>,
    wait: Option<u32>,
    /// A step counter shared by the runs on this host (the game host's call tree, #1991).
    shared: Option<u64>,
}

impl Host for TestHost {
    fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
        Ok(match (var.on, var.var) {
            (None, VarSlot::Local { index, .. }) => self.locals.get(&index).copied().unwrap_or_default(),
            (Some(r), VarSlot::Local { index, .. }) => self.remote.get(&(r.0, index)).copied().unwrap_or_default(),
            (_, VarSlot::Global { global }) => self.globals.get(&global.0).copied().unwrap_or_default(),
        })
    }
    fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
        let value = match var.var {
            VarSlot::Local { letter: VarLetter::Short, .. } => Value::Num(to_int_storage(value.num()) as f64),
            _ => value,
        };
        match (var.on, var.var) {
            (None, VarSlot::Local { index, .. }) => self.locals.insert(index, value),
            (Some(r), VarSlot::Local { index, .. }) => self.remote.insert((r.0, index), value),
            (_, VarSlot::Global { global }) => self.globals.insert(global.0, value),
        };
        Ok(())
    }
    fn ref_value(&mut self, r: RefIndex) -> Result<Value, String> {
        self.refs.get(r.0 as usize - 1).map(|f| Value::Ref(*f)).ok_or_else(|| format!("no reference {}", r.0))
    }
    fn call(&mut self, opcode: u16, on: Option<Value>, args: &[ArgValue]) -> Result<Value, String> {
        self.calls.push((opcode, on, args.to_vec()));
        if self.stops == Some(opcode) {
            self.stop = true;
        }
        if self.waits_on == Some(opcode) {
            self.wait = Some(4);
        }
        match opcode {
            GET_STAGE => Ok(Value::Num(7.0)),
            SET_STAGE if self.recurse => Err("recursion".into()),
            _ => Ok(Value::ZERO),
        }
    }
    fn skipped(&mut self, what: &VmError) {
        self.skipped.push(what.to_string());
    }
    fn take_return(&mut self) -> bool {
        std::mem::take(&mut self.stop)
    }
    fn take_wait(&mut self) -> Option<u32> {
        self.wait.take()
    }
    fn shared_steps(&mut self) -> Option<&mut u64> {
        self.shared.as_mut()
    }
}

fn num(v: f64) -> Token {
    Token::Num { value: v, text: format!("{v}") }
}
fn lit(text: &str) -> Token {
    Token::Num { value: text.parse().unwrap(), text: text.into() }
}
fn op(o: Op) -> Token {
    Token::Op { op: o }
}
fn short(i: u16) -> VarRef {
    VarRef { on: None, var: VarSlot::Local { index: i, letter: VarLetter::Short } }
}
fn float(i: u16) -> VarRef {
    VarRef { on: None, var: VarSlot::Local { index: i, letter: VarLetter::Float } }
}
fn var(v: VarRef) -> Token {
    Token::Var { var: v }
}
fn set(v: VarRef, e: Vec<Token>) -> Stmt {
    Stmt::Set { target: v, expr: Expr(e) }
}
fn call(opcode: u16, args: Vec<Arg>) -> Stmt {
    Stmt::Call { call: Call { on: None, opcode, has_params: !args.is_empty(), args } }
}
fn if_(arms: Vec<(Vec<Token>, Vec<Stmt>)>, otherwise: Option<Vec<Stmt>>) -> Stmt {
    Stmt::If { arms: arms.into_iter().map(|(c, b)| Arm { cond: Expr(c), body: b }).collect(), otherwise }
}
fn stray(m: Marker) -> Stmt {
    Stmt::Unmatched { marker: m, skip: Some(0), cond: if m == Marker::ElseIf { Some(Expr(vec![num(1.0)])) } else { None } }
}

fn run(stmts: &[Stmt], h: &mut TestHost) -> Result<Exit, VmError> {
    let t = table();
    Vm::new(&t, h, RunOpts { strict: true, max_steps: 1000 }).run(stmts)
}

#[test]
fn arithmetic_and_precedence_follow_the_postfix_order() {
    let mut h = TestHost::default();
    // set x to (2 + 3) * 4 - 10 / 4  → 2 3 + 4 * 10 4 / -
    let e = vec![num(2.0), num(3.0), op(Op::Add), num(4.0), op(Op::Mul), num(10.0), num(4.0), op(Op::Div), op(Op::Sub)];
    run(&[set(float(1), e)], &mut h).unwrap();
    assert_eq!(h.locals[&1], Value::Num(17.5));
    // Unary minus and modulo; `1 ~` is -1.
    run(&[set(float(2), vec![num(7.0), num(1.0), op(Op::Neg), op(Op::Mul)])], &mut h).unwrap();
    assert_eq!(h.locals[&2], Value::Num(-7.0));
    run(&[set(float(3), vec![num(17.0), num(5.0), op(Op::Mod)])], &mut h).unwrap();
    assert_eq!(h.locals[&3], Value::Num(2.0));
    // Vanilla division and modulo by zero return the dividend
    // [observed: w6d5_17_operators_div0_pow_mod_hex_bin_comments].
    run(&[set(float(4), vec![num(1.0), num(0.0), op(Op::Div)])], &mut h).unwrap();
    assert_eq!(h.locals[&4], Value::Num(1.0));
}

#[test]
fn comparisons_and_logic_give_one_or_zero() {
    let mut h = TestHost::default();
    let cases = [
        (vec![num(3.0), num(3.0), op(Op::Eq)], 1.0),
        (vec![num(3.0), num(4.0), op(Op::Ne)], 1.0),
        (vec![num(3.0), num(4.0), op(Op::Gt)], 0.0),
        (vec![num(3.0), num(4.0), op(Op::Le)], 1.0),
        (vec![num(2.0), num(0.0), op(Op::And)], 0.0),
        (vec![num(2.0), num(0.0), op(Op::Or)], 1.0),
        // A && B || C compiles to A B C || && (|| binds tighter, scripts.md §3.3).
        (vec![num(0.0), num(0.0), num(1.0), op(Op::Or), op(Op::And)], 0.0),
    ];
    for (i, (e, want)) in cases.into_iter().enumerate() {
        run(&[set(float(i as u16), e)], &mut h).unwrap();
        assert_eq!(h.locals[&(i as u16)], Value::Num(want), "case {i}");
    }
}

#[test]
fn integer_variables_truncate_and_literals_saturate() {
    // Observed in game (L5.quest.var_storage): truncation toward zero, out-of-range
    // doubles become i32::MIN, integer literals saturate at i32::MAX.
    assert_eq!(to_int_storage(2.7), 2);
    assert_eq!(to_int_storage(-2.7), -2);
    assert_eq!(to_int_storage(40000.0), 40000);
    assert_eq!(to_int_storage(2147483647.5), 2147483647);
    assert_eq!(to_int_storage(3000000000.5), i32::MIN);
    assert_eq!(to_int_storage(-3000000000.5), i32::MIN);
    assert_eq!(literal("3000000000", 3e9), 2147483647.0);
    assert_eq!(literal("3000000000.5", 3000000000.5), 3000000000.5);
    assert_eq!(literal("19.50", 19.5), 19.5);
    let mut h = TestHost::default();
    run(&[set(short(1), vec![lit("2.7")]), set(float(2), vec![lit("3000000000"), op(Op::Neg)])], &mut h).unwrap();
    assert_eq!(h.locals[&1], Value::Num(2.0));
    assert_eq!(h.locals[&2], Value::Num(-2147483647.0));
}

#[test]
fn if_chains_take_the_first_true_arm() {
    let mut h = TestHost::default();
    h.locals.insert(1, Value::Num(5.0));
    let chain = |h: &mut TestHost| {
        let s = if_(
            vec![
                (vec![var(short(1)), num(1.0), op(Op::Eq)], vec![set(short(2), vec![num(10.0)])]),
                (vec![var(short(1)), num(5.0), op(Op::Eq)], vec![set(short(2), vec![num(50.0)])]),
                (vec![var(short(1)), num(4.0), op(Op::Gt)], vec![set(short(2), vec![num(99.0)])]),
            ],
            Some(vec![set(short(2), vec![num(-1.0)])]),
        );
        run(&[s], h).unwrap();
        h.locals[&2]
    };
    assert_eq!(chain(&mut h), Value::Num(50.0));
    h.locals.insert(1, Value::Num(0.0));
    assert_eq!(chain(&mut h), Value::Num(-1.0));
}

#[test]
fn return_ends_the_whole_run_from_any_depth() {
    let mut h = TestHost::default();
    let body = vec![
        if_(vec![(vec![num(1.0)], vec![if_(vec![(vec![num(1.0)], vec![Stmt::Return])], None)])], None),
        set(short(1), vec![num(1.0)]),
    ];
    assert_eq!(run(&body, &mut h).unwrap(), Exit::Returned);
    assert!(!h.locals.contains_key(&1));
}

fn stray_elseif(cond: Vec<Token>) -> Stmt {
    Stmt::Unmatched { marker: Marker::ElseIf, skip: Some(0), cond: Some(Expr(cond)) }
}

#[test]
fn stray_markers_start_a_new_chain() {
    let mut h = TestHost::default();
    // EndIf with nothing open: no effect.
    run(&[stray(Marker::EndIf), set(short(1), vec![num(1.0)])], &mut h).unwrap();
    assert_eq!(h.locals[&1], Value::Num(1.0));
    // A stray ElseIf after a closed chain tests its condition and runs its body when
    // true (observed: BeatrixFX, L5.quest.stray_elseif); the statements after the
    // closing stray EndIf run either way.
    let body = |c: f64| {
        vec![
            if_(vec![(vec![num(0.0)], vec![set(short(9), vec![num(9.0)])])], None),
            stray_elseif(vec![num(c)]),
            set(short(1), vec![num(1.0)]),
            stray(Marker::EndIf),
            set(short(2), vec![num(2.0)]),
        ]
    };
    let mut h = TestHost::default();
    run(&body(1.0), &mut h).unwrap();
    assert_eq!(h.locals.get(&1), Some(&Value::Num(1.0)));
    assert_eq!(h.locals.get(&2), Some(&Value::Num(2.0)));
    let mut h = TestHost::default();
    run(&body(0.0), &mut h).unwrap();
    assert_eq!(h.locals.get(&1), None);
    assert_eq!(h.locals.get(&2), Some(&Value::Num(2.0)));
    // Several stray markers form one chain: the first true branch runs, the rest of the
    // chain is skipped up to its EndIf; a stray Else runs when nothing before it did.
    let chain = |a: f64, b: f64| {
        let mut h = TestHost::default();
        let body = vec![
            stray_elseif(vec![num(a)]),
            set(short(1), vec![num(1.0)]),
            stray_elseif(vec![num(b)]),
            set(short(2), vec![num(2.0)]),
            stray(Marker::Else),
            set(short(3), vec![num(3.0)]),
            stray(Marker::EndIf),
            set(short(4), vec![num(4.0)]),
        ];
        run(&body, &mut h).unwrap();
        (1..=4).filter(|i| h.locals.contains_key(i)).collect::<Vec<u16>>()
    };
    assert_eq!(chain(1.0, 1.0), vec![1, 4]);
    assert_eq!(chain(0.0, 1.0), vec![2, 4]);
    assert_eq!(chain(0.0, 0.0), vec![3, 4]);
    // A Return inside a stray branch ends the run.
    let mut h = TestHost::default();
    let body = vec![stray_elseif(vec![num(1.0)]), Stmt::Return, stray(Marker::EndIf), set(short(1), vec![num(1.0)])];
    assert_eq!(run(&body, &mut h).unwrap(), Exit::Returned);
    assert!(h.locals.is_empty());
    // A continuation marker inside an Else body ends the chain: the rest of the Else
    // body does not run, the statement after the If does.
    let mut h = TestHost::default();
    let body = vec![
        if_(
            vec![(vec![num(0.0)], vec![set(short(1), vec![num(1.0)])])],
            Some(vec![set(short(2), vec![num(2.0)]), stray(Marker::ElseIf), set(short(3), vec![num(3.0)])]),
        ),
        set(short(4), vec![num(4.0)]),
    ];
    run(&body, &mut h).unwrap();
    assert_eq!(h.locals.get(&2), Some(&Value::Num(2.0)));
    assert_eq!(h.locals.get(&3), None);
    assert_eq!(h.locals.get(&4), Some(&Value::Num(4.0)));
}

#[test]
fn classic_and_and_or_evaluate_both_sides() {
    // `if 0 && GetStage …` and `if 1 || GetStage …` still make the call: classic
    // expressions do not short-circuit [observed: o5_01, observer-checks.md check 51;
    // script-language.md §4], only `eval` does [documented: Eval].
    let get = || Token::Call { call: Call { on: None, opcode: GET_STAGE, has_params: true, args: vec![Arg::Ref(RefIndex(1))] } };
    let cases = [
        (vec![num(0.0), get(), op(Op::And)], 0.0),
        (vec![num(1.0), get(), op(Op::Or)], 1.0),
        // `0 == 1 && GetStage … == 0`: the left comparison is false, the call still runs.
        (vec![num(0.0), num(1.0), op(Op::Eq), get(), num(0.0), op(Op::Eq), op(Op::And)], 0.0),
    ];
    for (i, (e, want)) in cases.into_iter().enumerate() {
        let mut h = TestHost { refs: vec![0x0010_4C1C], ..Default::default() };
        run(&[if_(vec![(e, vec![set(short(1), vec![num(1.0)])])], None)], &mut h).unwrap();
        assert_eq!(h.calls.len(), 1, "case {i}: the right side's call runs");
        assert_eq!(h.locals.get(&1).copied().unwrap_or_default(), Value::Num(want), "case {i}");
    }
}

#[test]
fn a_host_return_request_ends_the_run() {
    // RemoveMe "acts like a return": the host asks the VM to stop after the call.
    struct Stopper(TestHost, bool);
    impl Host for Stopper {
        fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
            self.0.get_var(var)
        }
        fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
            self.0.set_var(var, value)
        }
        fn ref_value(&mut self, r: RefIndex) -> Result<Value, String> {
            self.0.ref_value(r)
        }
        fn call(&mut self, opcode: u16, on: Option<Value>, args: &[ArgValue]) -> Result<Value, String> {
            self.1 = opcode == DISABLE;
            self.0.call(opcode, on, args)
        }
        fn take_return(&mut self) -> bool {
            std::mem::take(&mut self.1)
        }
    }
    let mut h = Stopper(TestHost::default(), false);
    let t = table();
    let body = vec![if_(vec![(vec![num(1.0)], vec![call(DISABLE, vec![])])], None), set(short(1), vec![num(1.0)])];
    let exit = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 1000 }).run(&body).unwrap();
    assert_eq!(exit, Exit::Returned);
    assert!(h.0.locals.is_empty());
}

#[test]
fn calls_resolve_references_variables_and_enums() {
    let mut h = TestHost { refs: vec![0x0010_4C1C, 0x14], ..Default::default() };
    h.locals.insert(3, Value::Num(25.0));
    let s = Stmt::Call {
        call: Call {
            on: Some(RefIndex(2)),
            opcode: SET_STAGE,
            has_params: true,
            args: vec![Arg::Ref(RefIndex(1)), Arg::Var(short(3)), Arg::Enum(7), Arg::String("x".into())],
        },
    };
    run(&[s], &mut h).unwrap();
    let (opc, on, args) = &h.calls[0];
    assert_eq!(*opc, SET_STAGE);
    assert_eq!(*on, Some(Value::Ref(0x14)));
    assert_eq!(
        args,
        &vec![
            ArgValue::Value(Value::Ref(0x0010_4C1C)),
            ArgValue::Value(Value::Num(25.0)),
            ArgValue::Enum(7),
            ArgValue::Str("x".into())
        ]
    );
    // A call inside an expression: if GetStage VCG01 == 7.
    let mut h = TestHost { refs: vec![0x0010_4C1C], ..Default::default() };
    let c = Token::Call { call: Call { on: None, opcode: GET_STAGE, has_params: true, args: vec![Arg::Ref(RefIndex(1))] } };
    run(&[if_(vec![(vec![c, num(7.0), op(Op::Eq)], vec![set(short(1), vec![num(1.0)])])], None)], &mut h).unwrap();
    assert_eq!(h.locals[&1], Value::Num(1.0));
}

#[test]
fn unknown_opcodes_fail_strict_runs_and_are_skipped_otherwise() {
    let t = table();
    let body = vec![call(0x127C, vec![]), set(short(1), vec![num(1.0)])];
    let mut h = TestHost::default();
    let e = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 100 }).run(&body).unwrap_err();
    assert_eq!(e, VmError::UnknownOpcode(0x127C));
    let mut h = TestHost::default();
    Vm::new(&t, &mut h, RunOpts { strict: false, max_steps: 100 }).run(&body).unwrap();
    assert_eq!(h.locals[&1], Value::Num(1.0));
    assert_eq!(h.skipped.len(), 1);
    assert!(h.calls.is_empty());
}

#[test]
fn runs_on_a_shared_counter_draw_on_one_budget() {
    // #1991: a host that shares its counter (the game, across the runs nested under the
    // outermost one) gives the runs one budget between them.
    let t = table();
    let body: Vec<Stmt> = (0..3).map(|_| call(DISABLE, vec![])).collect();
    let opts = RunOpts { strict: true, max_steps: 10 };
    let mut h = TestHost { shared: Some(0), ..Default::default() };
    let mut first = Vm::new(&t, &mut h, opts);
    first.run(&body).unwrap();
    let used = first.steps();
    assert!(used > 5 && used <= 10, "three calls take {used} steps");
    assert_eq!(h.shared, Some(used), "the run counted on the shared counter");
    // The same again on that counter goes past the budget of ten.
    let e = Vm::new(&t, &mut h, opts).run(&body).unwrap_err();
    assert_eq!(e, VmError::Budget(10));
    assert!(h.calls.len() < 6, "the second run stopped partway: {} calls", h.calls.len());
    // Without a shared counter each run has the whole budget.
    let mut h = TestHost::default();
    Vm::new(&t, &mut h, opts).run(&body).unwrap();
    Vm::new(&t, &mut h, opts).run(&body).unwrap();
    assert_eq!(h.calls.len(), 6);
}

#[test]
fn the_step_budget_stops_long_runs() {
    let t = table();
    let body: Vec<Stmt> = (0..20).map(|_| call(DISABLE, vec![])).collect();
    let mut h = TestHost::default();
    let e = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 10 }).run(&body).unwrap_err();
    assert_eq!(e, VmError::Budget(10));
    // A host failure aborts the run with the host's message.
    let mut h = TestHost { recurse: true, ..Default::default() };
    let e = Vm::new(&t, &mut h, RunOpts::default()).run(&[call(SET_STAGE, vec![]), call(DISABLE, vec![])]).unwrap_err();
    assert_eq!(e, VmError::Host("recursion".into()));
    assert_eq!(h.calls.len(), 1);
}

#[test]
fn malformed_expressions_are_errors() {
    let mut h = TestHost::default();
    assert!(matches!(run(&[set(short(1), vec![op(Op::Add)])], &mut h), Err(VmError::Expression(_))));
    assert!(matches!(run(&[set(short(1), vec![num(1.0), num(2.0)])], &mut h), Err(VmError::Expression(_))));
    assert!(matches!(run(&[set(short(1), vec![])], &mut h), Err(VmError::Expression(_))));
}

/// An `if` whose expression leaves two values (`GetStage Q 100 == 1`, GetStage given an
/// extra argument, as three INFO begin scripts of FalloutNV.esm are compiled) stops the
/// script: neither arm runs and nothing after it [observed 2026-10-30, capture
/// o4_00_probe: in the original such an `if` failed the script call, the statement before
/// it had run and neither arm's ran; docs/handoff/observer-checks.md check 32].
#[test]
fn an_if_leaving_two_values_stops_the_script() {
    let mut h = TestHost::default();
    let body = [
        set(short(1), vec![num(7.0)]),
        if_(vec![(vec![num(5.0), num(100.0), num(1.0), op(Op::Eq)], vec![set(short(1), vec![num(1.0)])])], Some(vec![set(short(1), vec![num(2.0)])])),
        set(short(1), vec![num(3.0)]),
    ];
    assert!(matches!(run(&body, &mut h), Err(VmError::Expression(_))));
    assert_eq!(h.locals[&1], Value::Num(7.0));
}

#[test]
fn decoded_bytecode_runs() {
    // set fTimer (float 2) to fTimer - 0.5 ; if fTimer < 1, Disable ; endif
    // as compiled bytes: Set f 2, expression " f\x02\x00 0.5 -"; If skip 1 " f\x02\x00 1 <";
    // call Disable (no parameter block); EndIf.
    fn le16(v: u16) -> Vec<u8> {
        v.to_le_bytes().to_vec()
    }
    fn st(op: u16, body: &[u8]) -> Vec<u8> {
        [le16(op), le16(body.len() as u16), body.to_vec()].concat()
    }
    let e1 = [b" f".to_vec(), le16(2), b" 0.5 -".to_vec()].concat();
    let set_b = st(0x15, &[vec![b'f'], le16(2), le16(e1.len() as u16), e1].concat());
    let e2 = [b" f".to_vec(), le16(2), b" 1 <".to_vec()].concat();
    let if_b = st(0x16, &[le16(1), le16(e2.len() as u16), e2].concat());
    let bytes = [set_b, if_b, st(DISABLE, &[]), st(0x19, &[])].concat();
    let t = table();
    let d = fnv_script::decode(&bytes, &t);
    assert_eq!(d.report.raw_total(), 0);
    let mut h = TestHost::default();
    h.locals.insert(2, Value::Num(1.2));
    Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 100 }).run(&d.program.top).unwrap();
    assert!((h.locals[&2].num() - 0.7).abs() < 1e-12);
    assert_eq!(h.calls.len(), 1);
    assert_eq!(h.calls[0].0, DISABLE);
}

#[test]
fn a_call_that_stops_the_script_inside_a_set_leaves_the_variable() {
    // set x to GetStage … with the host ending the run in the call: x keeps its value
    // and nothing after it runs (docs/spec-notes/scripts.md §4.2).
    let mut h = TestHost { stops: Some(GET_STAGE), refs: vec![0x100], ..TestHost::default() };
    h.locals.insert(1, Value::Num(5.0));
    let c = Token::Call { call: Call { on: None, opcode: GET_STAGE, has_params: true, args: vec![Arg::Ref(RefIndex(1))] } };
    let exit = run(&[set(float(1), vec![c]), set(float(2), vec![num(1.0)])], &mut h).unwrap();
    assert_eq!(exit, Exit::Returned);
    assert_eq!(h.locals[&1], Value::Num(5.0));
    assert!(!h.locals.contains_key(&2));
}

#[test]
fn a_wait_stops_the_run_and_resume_goes_on_after_it() {
    // JIP's ScriptWait [documented: ScriptWait, "When the time expires, the script will
    // continue from the wait point"]: the run stops after the call; resuming goes on with
    // the next statement inside the arm taken and then after the If, without testing the
    // arms again or running what came before.
    let t = table();
    let mut h = TestHost { waits_on: Some(DISABLE), ..TestHost::default() };
    let body = vec![
        set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]),
        if_(
            vec![(vec![var(short(9))], vec![set(short(2), vec![num(5.0)])])],
            Some(vec![set(short(2), vec![num(1.0)]), call(DISABLE, vec![]), set(short(2), vec![num(2.0)])]),
        ),
        set(short(3), vec![num(3.0)]),
    ];
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 1000 });
    assert_eq!(vm.run(&body).unwrap(), Exit::Waiting);
    let (cycles, at) = vm.take_wait().expect("a wait");
    assert_eq!(cycles, 4);
    // The If at 1, its Else (the arm after its one ElseIf-less arm), the call at 1.
    assert_eq!(at, vec![(1, 1), (1, 0)]);
    assert_eq!(h.locals[&1], Value::Num(1.0));
    assert_eq!(h.locals[&2], Value::Num(1.0));
    assert!(!h.locals.contains_key(&3));
    // The arm's condition now holds, but the run goes on in the Else it took.
    h.locals.insert(9, Value::Num(1.0));
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 1000 });
    assert_eq!(vm.resume(&body, &at).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&1], Value::Num(1.0), "nothing before the wait runs again");
    assert_eq!(h.locals[&2], Value::Num(2.0));
    assert_eq!(h.locals[&3], Value::Num(3.0));
    // A host that never asks to wait: the same run finishes.
    let mut h = TestHost::default();
    assert_eq!(run(&body, &mut h).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&2], Value::Num(2.0));
}

#[test]
fn duplicate_label_loops_jump_to_latest_seen_label() {
    // Consecutive loops reusing the same `Label 7` / `Goto 7` inside nested `If` arms:
    // each loop must jump to its own most-recently-executed `Label 7` instead of
    // looping back to the first `Label 7` and exhausting the step budget.
    let loop_block = |count_var: u16, limit: f64| -> Vec<Stmt> {
        vec![
            Stmt::Label { n: 7 },
            if_(
                vec![(
                    vec![var(short(1)), num(limit), op(Op::Lt)],
                    vec![
                        set(short(count_var), vec![var(short(count_var)), num(1.0), op(Op::Add)]),
                        set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]),
                        Stmt::GoTo { n: 7 },
                    ],
                )],
                Some(vec![set(short(1), vec![num(0.0)])]),
            ),
        ]
    };

    let mut inner = vec![set(short(1), vec![num(0.0)])];
    inner.extend(loop_block(2, 3.0));
    inner.extend(loop_block(3, 4.0));
    inner.extend(loop_block(4, 2.0));
    inner.push(set(short(5), vec![num(1.0)])); // bUpdated = 1

    let body = vec![if_(vec![(vec![var(short(5)), num(0.0), op(Op::Le)], inner)], None)];
    let t = table();
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm.run(&body).unwrap(), Exit::Finished);
    assert!(vm.steps() < 500, "unexpected step count: {}", vm.steps());
    assert_eq!(h.locals[&2], Value::Num(3.0));
    assert_eq!(h.locals[&3], Value::Num(4.0));
    assert_eq!(h.locals[&4], Value::Num(2.0));
    assert_eq!(h.locals[&5], Value::Num(1.0));
}

#[test]
fn unvisited_forward_goto_falls_through_and_visited_backward_goto_loops() {
    // In xNVSE 6.4.9, `Label n` is registered dynamically only when execution passes over it:
    // forward `GoTo 7` before `Label 7` falls through cleanly without jumping, while backward
    // `GoTo 7` after `Label 7` jumps to the most recently executed `Label 7`
    // [observed: w6d5_20_foreach_edges_and_label_goto; wave4_nested_if_label_goto.json].
    let body = vec![
        set(short(1), vec![num(1.0)]),
        Stmt::GoTo { n: 7 },
        set(short(1), vec![num(99.0)]), // reached because Label 7 is not yet visited
        Stmt::Label { n: 7 },
        set(short(2), vec![num(2.0)]),
        // Second Label 7 loop still binds to this later Label 7 once executed.
        Stmt::Label { n: 7 },
        if_(
            vec![(
                vec![var(short(3)), num(2.0), op(Op::Lt)],
                vec![
                    set(short(3), vec![var(short(3)), num(1.0), op(Op::Add)]),
                    Stmt::GoTo { n: 7 },
                ],
            )],
            None,
        ),
    ];
    let mut h = TestHost::default();
    assert_eq!(run(&body, &mut h).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&1], Value::Num(99.0));
    assert_eq!(h.locals[&2], Value::Num(2.0));
    assert_eq!(h.locals[&3], Value::Num(2.0));
}

#[test]
fn nested_udf_call_reusing_same_label_does_not_corrupt_caller() {
    struct NestedUdfHost {
        caller_locals: BTreeMap<u16, Value>,
        udf_runs: u32,
        table: FunctionTable,
    }
    impl Host for NestedUdfHost {
        fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
            match var.var {
                VarSlot::Local { index, .. } => Ok(self.caller_locals.get(&index).copied().unwrap_or_default()),
                _ => Ok(Value::default()),
            }
        }
        fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
            if let VarSlot::Local { index, .. } = var.var {
                self.caller_locals.insert(index, value);
            }
            Ok(())
        }
        fn ref_value(&mut self, r: RefIndex) -> Result<Value, String> {
            Ok(Value::Ref(r.0 as u32))
        }
        fn call(&mut self, _opcode: u16, _on: Option<Value>, _args: &[ArgValue]) -> Result<Value, String> {
            // Simulate a nested UDF invocation that also executes two `Label 7` / `Goto 7` loops.
            let mut sub_host = TestHost::default();
            let sub_body = vec![
                Stmt::Label { n: 7 },
                if_(
                    vec![(vec![var(short(1)), num(2.0), op(Op::Lt)], vec![set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]), Stmt::GoTo { n: 7 }])],
                    None,
                ),
                Stmt::Label { n: 7 },
                if_(
                    vec![(vec![var(short(2)), num(2.0), op(Op::Lt)], vec![set(short(2), vec![var(short(2)), num(1.0), op(Op::Add)]), Stmt::GoTo { n: 7 }])],
                    None,
                ),
            ];
            let exit = Vm::new(&self.table, &mut sub_host, RunOpts { strict: true, max_steps: 200 })
                .run(&sub_body)
                .map_err(|e| e.to_string())?;
            assert_eq!(exit, Exit::Finished);
            assert_eq!(sub_host.locals[&1], Value::Num(2.0));
            assert_eq!(sub_host.locals[&2], Value::Num(2.0));
            self.udf_runs += 1;
            Ok(Value::Num(1.0))
        }
    }

    let caller_body = vec![
        // First Label 7 (decoy)
        Stmt::Label { n: 7 },
        set(short(9), vec![var(short(9)), num(1.0), op(Op::Add)]),
        // Second Label 7 (active loop)
        Stmt::Label { n: 7 },
        call(DISABLE, vec![]),
        if_(
            vec![(
                vec![var(short(1)), num(2.0), op(Op::Lt)],
                vec![set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]), Stmt::GoTo { n: 7 }],
            )],
            None,
        ),
    ];
    let t = table();
    let mut host = NestedUdfHost { caller_locals: BTreeMap::new(), udf_runs: 0, table: table() };
    let exit = Vm::new(&t, &mut host, RunOpts { strict: true, max_steps: 500 }).run(&caller_body).unwrap();
    assert_eq!(exit, Exit::Finished);
    assert_eq!(host.caller_locals[&9], Value::Num(1.0), "caller must not jump back to the first Label 7");
    assert_eq!(host.caller_locals[&1], Value::Num(2.0));
    assert_eq!(host.udf_runs, 3);
}

#[test]
fn script_wait_resume_in_duplicate_label_loop_jumps_back_not_forward() {
    // Two consecutive `Label 7` / `GoTo 7` loops where loop 1 hits `ScriptWait` on its
    // first iteration before `GoTo 7`. On resume (`seen` starts empty), `GoTo 7` must
    // resolve to loop 1's preceding `Label 7` rather than jumping forward to loop 2's
    // `Label 7`.
    let body = vec![
        // Loop 1: count var 1 from 0 to 3, waiting once on iteration 1.
        Stmt::Label { n: 7 },
        set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]),
        if_(
            vec![(vec![var(short(1)), num(1.0), op(Op::Eq)], vec![call(DISABLE, vec![])])],
            None,
        ),
        if_(
            vec![(vec![var(short(1)), num(3.0), op(Op::Lt)], vec![Stmt::GoTo { n: 7 }])],
            None,
        ),
        // Loop 2: also uses `Label 7`, counts var 2 from 0 to 2.
        Stmt::Label { n: 7 },
        set(short(2), vec![var(short(2)), num(1.0), op(Op::Add)]),
        if_(
            vec![(vec![var(short(2)), num(2.0), op(Op::Lt)], vec![Stmt::GoTo { n: 7 }])],
            None,
        ),
        set(short(3), vec![num(1.0)]),
    ];
    let t = table();
    let mut h = TestHost { waits_on: Some(DISABLE), ..TestHost::default() };
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm.run(&body).unwrap(), Exit::Waiting);
    let (_cycles, at) = vm.take_wait().expect("wait in loop 1");
    assert_eq!(h.locals[&1], Value::Num(1.0));
    assert!(!h.locals.contains_key(&2));

    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm.resume(&body, &at).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&1], Value::Num(3.0), "resume must finish loop 1 instead of jumping forward to loop 2");
    assert_eq!(h.locals[&2], Value::Num(2.0), "loop 2 must still run cleanly after loop 1");
    assert_eq!(h.locals[&3], Value::Num(1.0));
}

#[test]
fn goto_escapes_while_and_foreach_to_enclosing_label() {
    use fnv_script::vm::{ExtStore, VarKind};

    struct ExtHost {
        locals: BTreeMap<u16, Value>,
        ext: ExtStore,
    }
    impl Host for ExtHost {
        fn get_var(&mut self, var: &VarRef) -> Result<Value, String> {
            match var.var {
                VarSlot::Local { index, .. } => Ok(self.locals.get(&index).copied().unwrap_or_default()),
                _ => Ok(Value::default()),
            }
        }
        fn set_var(&mut self, var: &VarRef, value: Value) -> Result<(), String> {
            if let VarSlot::Local { index, .. } = var.var {
                self.locals.insert(index, value);
            }
            Ok(())
        }
        fn ref_value(&mut self, r: RefIndex) -> Result<Value, String> {
            Ok(Value::Ref(r.0 as u32))
        }
        fn call(&mut self, _opcode: u16, _on: Option<Value>, _args: &[ArgValue]) -> Result<Value, String> {
            Ok(Value::ZERO)
        }
        fn ext(&mut self) -> Option<&mut ExtStore> {
            Some(&mut self.ext)
        }
        fn var_kind(&mut self, var: &VarRef) -> VarKind {
            match var.var {
                VarSlot::Local { index: 9, .. } => VarKind::String,
                _ => VarKind::Value,
            }
        }
    }

    let xvar = |index: u16| XExpr::Var { var: short(index), form: false };
    let body = vec![
        // Part 1: `GoTo 1` escapes `Stmt::While` back to the enclosing `Label 1` twice.
        Stmt::Label { n: 1 },
        set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]),
        Stmt::While {
            cond: XExpr::Binary {
                op: XOp::Lt,
                l: Box::new(xvar(1)),
                r: Box::new(XExpr::Num { value: 3.0, text: "3".into() }),
            },
            body: vec![
                set(short(2), vec![var(short(2)), num(1.0), op(Op::Add)]),
                Stmt::GoTo { n: 1 },
            ],
        },
        // Part 2: `GoTo 2` escapes `Stmt::ForEach` back to a visited enclosing `Label 2`,
        // while an unvisited `GoTo 99` inside `ForEach` falls through cleanly.
        Stmt::Label { n: 2 },
        if_(
            vec![(
                vec![var(short(4)), num(0.0), op(Op::Eq)],
                vec![
                    set(short(4), vec![num(1.0)]),
                    Stmt::ForEach {
                        head: XForEach {
                            var: XExpr::Var { var: short(9), form: false },
                            source: XExpr::Str { s: "abcd".into() },
                        },
                        body: vec![
                            set(short(3), vec![var(short(3)), num(1.0), op(Op::Add)]),
                            Stmt::GoTo { n: 99 }, // unvisited: falls through cleanly
                            if_(
                                vec![(vec![var(short(3)), num(2.0), op(Op::Eq)], vec![Stmt::GoTo { n: 2 }])],
                                None,
                            ),
                        ],
                    },
                    set(short(6), vec![num(99.0)]), // skipped when GoTo 2 escapes ForEach
                ],
            )],
            None,
        ),
        set(short(5), vec![num(1.0)]),
    ];
    let t = table();
    let mut h = ExtHost { locals: BTreeMap::new(), ext: ExtStore::default() };
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm.run(&body).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&1], Value::Num(3.0));
    assert_eq!(h.locals[&2], Value::Num(2.0), "While escaped via GoTo 1 on iterations 1 and 2");
    assert_eq!(h.locals[&3], Value::Num(2.0), "ForEach escaped via GoTo 2 on the 2nd character");
    assert_eq!(h.locals[&4], Value::Num(1.0));
    assert!(!h.locals.contains_key(&6), "statement after ForEach inside if must be skipped");
    assert_eq!(h.locals[&5], Value::Num(1.0));
}

#[test]
fn infinite_label_goto_hits_step_budget() {
    let body = vec![Stmt::Label { n: 1 }, Stmt::GoTo { n: 1 }];
    let t = table();
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 50 });
    assert!(matches!(vm.run(&body), Err(VmError::Budget(_))));
}

#[test]
fn computed_goto_expr_trampoline_edges_and_budget() {
    let xvar = |index: u16| XExpr::Var { var: short(index), form: false };
    // Computed trampoline dispatch to runtime-visited labels:
    //   var 1 = stack pointer, var 2 = dispatch count, var 3 = trace sum, var 4 = init flag
    //   init pass visits label 10 and label 20 inside an If, then sets v4=1, v1=10
    //   label 1 -> if v1: v2 += 1; goTo v1
    //   label 10 -> if v4: v3 += 10; v1 = 20; goTo 1
    //   label 20 -> if v4: v3 += 20; v1 = 0; goTo 1
    let body = vec![
        if_(
            vec![(
                vec![var(short(4)), num(0.0), op(Op::Eq)],
                vec![
                    Stmt::Label { n: 10 },
                    if_(
                        vec![(
                            vec![var(short(4))],
                            vec![
                                set(short(3), vec![var(short(3)), num(10.0), op(Op::Add)]),
                                set(short(1), vec![num(20.0)]),
                                Stmt::GoTo { n: 1 },
                            ],
                        )],
                        None,
                    ),
                    Stmt::Label { n: 20 },
                    if_(
                        vec![(
                            vec![var(short(4))],
                            vec![
                                set(short(3), vec![var(short(3)), num(20.0), op(Op::Add)]),
                                set(short(1), vec![num(0.0)]),
                                Stmt::GoTo { n: 1 },
                            ],
                        )],
                        None,
                    ),
                    set(short(4), vec![num(1.0)]),
                    set(short(1), vec![num(10.0)]),
                ],
            )],
            None,
        ),
        Stmt::Label { n: 1 },
        if_(
            vec![(
                vec![var(short(1))],
                vec![
                    set(short(2), vec![var(short(2)), num(1.0), op(Op::Add)]),
                    Stmt::GoToExpr { expr: xvar(1) },
                ],
            )],
            None,
        ),
        Stmt::Return,
    ];
    let t = table();
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm.run(&body).unwrap(), Exit::Returned);
    assert_eq!(h.locals[&1], Value::Num(0.0));
    assert_eq!(h.locals[&2], Value::Num(2.0));
    assert_eq!(h.locals[&3], Value::Num(30.0));

    // NaN / Inf / out-of-i32-range safely fall through without jumping.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e20] {
        let body = vec![
            Stmt::GoToExpr { expr: XExpr::Num { value: bad, text: String::new() } },
            set(short(1), vec![num(7.0)]),
            Stmt::Label { n: 0 },
        ];
        let mut h = TestHost::default();
        let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 50 });
        assert_eq!(vm.run(&body).unwrap(), Exit::Finished);
        assert_eq!(h.locals[&1], Value::Num(7.0), "bad target {bad} must not jump to Label 0");
    }

    // Negative / unmatched target falls through cleanly without aborting (matching xNVSE 6.4.9).
    let unmatched = vec![
        Stmt::GoToExpr { expr: XExpr::Num { value: -5.0, text: "-5".into() } },
        set(short(1), vec![num(99.0)]),
    ];
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 50 });
    assert_eq!(vm.run(&unmatched).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&1], Value::Num(99.0));

    // Infinite computed GoTo loop hits step budget.
    let loop_body = vec![
        set(short(1), vec![num(1.0)]),
        Stmt::Label { n: 1 },
        Stmt::GoToExpr { expr: xvar(1) },
    ];
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 50 });
    assert!(matches!(vm.run(&loop_body), Err(VmError::Budget(_))));
}

#[test]
fn computed_goto_expr_reused_label_jumps_to_latest_executed_label() {
    let xvar = |index: u16| XExpr::Var { var: short(index), form: false };
    let t = table();

    // Direct same-list computed GoToExpr with a reused Label 7:
    // the second loop must jump to the second (most recently executed) Label 7.
    let direct_body = vec![
        set(short(1), vec![num(7.0)]), // computed target = 7
        Stmt::Label { n: 7 },
        set(short(2), vec![var(short(2)), num(1.0), op(Op::Add)]),
        if_(vec![(vec![var(short(2)), num(2.0), op(Op::Lt)], vec![Stmt::GoToExpr { expr: xvar(1) }])], None),
        // Reuse Label 7 in the same statement list.
        Stmt::Label { n: 7 },
        set(short(3), vec![var(short(3)), num(1.0), op(Op::Add)]),
        if_(vec![(vec![var(short(3)), num(3.0), op(Op::Lt)], vec![Stmt::GoToExpr { expr: xvar(1) }])], None),
    ];
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm.run(&direct_body).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&2], Value::Num(2.0), "first Label 7 must not be re-entered");
    assert_eq!(h.locals[&3], Value::Num(3.0), "second Label 7 must run 3 iterations");

    // Nested-If computed GoToExpr loops reusing Label 7 also jump to the latest executed Label 7.
    let loop_block = |count_var: u16, limit: f64| -> Vec<Stmt> {
        vec![
            Stmt::Label { n: 7 },
            if_(
                vec![(
                    vec![var(short(1)), num(limit), op(Op::Lt)],
                    vec![
                        set(short(count_var), vec![var(short(count_var)), num(1.0), op(Op::Add)]),
                        set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]),
                        Stmt::GoToExpr { expr: xvar(6) },
                    ],
                )],
                Some(vec![set(short(1), vec![num(0.0)])]),
            ),
        ]
    };
    let mut nested_body = vec![set(short(1), vec![num(0.0)]), set(short(6), vec![num(7.0)])];
    nested_body.extend(loop_block(2, 2.0));
    nested_body.extend(loop_block(3, 3.0));
    let mut h2 = TestHost::default();
    let mut vm2 = Vm::new(&t, &mut h2, RunOpts { strict: true, max_steps: 500 });
    assert_eq!(vm2.run(&nested_body).unwrap(), Exit::Finished);
    assert_eq!(h2.locals[&2], Value::Num(2.0));
    assert_eq!(h2.locals[&3], Value::Num(3.0));
}

#[test]
fn stray_arm_label_does_not_record_subslice_index() {
    // A `Stmt::Label` executed inside a stray `Else` arm runs over a subslice of `stmts`.
    // It must not record its subslice-relative index `0` into `self.labels`, which would
    // otherwise cause a later `GoTo 1` to mis-jump to statement `0` of the enclosing block.
    let body = vec![
        set(short(1), vec![var(short(1)), num(1.0), op(Op::Add)]),
        Stmt::Unmatched { marker: Marker::Else, skip: None, cond: None },
        Stmt::Label { n: 1 },
        set(short(2), vec![num(10.0)]),
        Stmt::Unmatched { marker: Marker::EndIf, skip: None, cond: None },
        Stmt::GoTo { n: 1 },
        set(short(3), vec![num(42.0)]),
    ];
    let t = table();
    let mut h = TestHost::default();
    let mut vm = Vm::new(&t, &mut h, RunOpts { strict: true, max_steps: 50 });
    assert_eq!(vm.run(&body).unwrap(), Exit::Finished);
    assert_eq!(h.locals[&1], Value::Num(1.0), "statement 0 must not be re-entered");
    assert_eq!(h.locals[&2], Value::Num(10.0), "stray arm body ran once");
    assert_eq!(h.locals[&3], Value::Num(42.0), "GoTo 1 fell through cleanly");
}
