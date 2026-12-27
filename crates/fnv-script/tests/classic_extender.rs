use fnv_script::ir::{RefIndex, VarRef, XCall};
use fnv_script::vm::{ArgValue, Host, RunOpts, Value, Vm, VmError, XVal};
use fnv_script::FunctionTable;

#[derive(Default)]
struct HostState {
    refs: Vec<u32>,
    loaded: bool,
    value: Value,
    calls: Vec<(Option<Value>, Vec<XVal>)>,
    call_names: Vec<String>,
    no_ref_calls: Vec<String>,
    fail_ext: bool,
    skips: Vec<String>,
}

impl Host for HostState {
    fn get_var(&mut self, _: &VarRef) -> Result<Value, String> {
        Ok(self.value)
    }

    fn set_var(&mut self, _: &VarRef, value: Value) -> Result<(), String> {
        self.value = value;
        Ok(())
    }

    fn ref_value(&mut self, reference: RefIndex) -> Result<Value, String> {
        self.refs.get(usize::from(reference.0) - 1).copied().map(Value::Ref).ok_or_else(|| "missing reference".into())
    }

    fn call(&mut self, _: u16, _: Option<Value>, _: &[ArgValue]) -> Result<Value, String> {
        panic!("the classic extender call must use its named handler")
    }

    fn game_loaded(&mut self, restarted: bool) -> bool {
        assert!(!restarted);
        !std::mem::replace(&mut self.loaded, true)
    }

    fn ext_call(&mut self, name: &str, on: Option<Value>, args: &[XVal]) -> Option<Result<XVal, String>> {
        if self.fail_ext {
            return Some(Err("extender host failure".into()));
        }
        self.call_names.push(name.to_owned());
        self.calls.push((on, args.to_vec()));
        Some(Ok(match name {
            "getinistring" => XVal::Str("fixture text".into()),
            "setinifloat" | "projectuitile" => XVal::Num(0.0),
            _ => XVal::Ref(0x1234),
        }))
    }

    fn no_reference_call(&mut self, name: &str, _on: Option<Value>, _call: &XCall) {
        self.no_ref_calls.push(name.to_string());
    }

    fn skipped(&mut self, error: &VmError) {
        self.skips.push(error.to_string());
    }
}

fn table() -> FunctionTable {
    FunctionTable::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json")).unwrap()
}

fn run_with(table: &FunctionTable, host: &mut HostState, bytes: &[u8], strict: bool) -> Result<(), VmError> {
    let decoded = fnv_script::decode(bytes, table);
    let mut vm = Vm::new(table, host, RunOpts { strict, ..RunOpts::default() });
    vm.run(&decoded.program.top).map(|_| ())
}

fn run(table: &FunctionTable, host: &mut HostState, bytes: &[u8]) -> Result<(), VmError> {
    run_with(table, host, bytes, true)
}

#[test]
fn classic_extender_values_reach_the_existing_load_and_editor_id_handlers() {
    let table = table();
    let mut host = HostState::default();
    // Two Set statements containing classic GetGameLoaded and EditorIDToFormID expressions.
    let loaded = b"\x15\0\x0b\0s\x01\0\x06\0 X\xac\x14\0\0";
    run(&table, &mut host, loaded).unwrap();
    assert_eq!(host.value, Value::Num(1.0));
    run(&table, &mut host, loaded).unwrap();
    assert_eq!(host.value, Value::Num(0.0));

    let editor_id = b"\x15\0\x18\0f\x01\0\x13\0 X\x28\x31\x0d\0\x01\0\x09\0TestLight";
    run(&table, &mut host, editor_id).unwrap();
    assert_eq!(host.value, Value::Ref(0x1234));
    assert_eq!(host.call_names, ["editoridtoformid"]);
    assert_eq!(host.calls, [(None, vec![XVal::Str("TestLight".into())])]);
}

#[test]
fn catalogue_strings_decode_at_each_position_with_optional_operands() {
    let table = table();
    let mut host = HostState::default();
    // GetINIString with its optional filename omitted, then SetINIFloat with
    // key, tagged float (2.5), and the filename after the value.
    let get = b"\x7b\x22\x07\0\x01\0\x03\0K:X";
    let set = b"\x7c\x22\x14\0\x03\0\x03\0K:Xz\0\0\0\0\0\0\x04\x40\x02\0ab";
    run(&table, &mut host, get).unwrap();
    run(&table, &mut host, set).unwrap();
    assert_eq!(host.call_names, ["getinistring", "setinifloat"]);
    assert_eq!(host.calls, [
        (None, vec![XVal::Str("K:X".into())]),
        (None, vec![XVal::Str("K:X".into()), XVal::Num(2.5), XVal::Str("ab".into())]),
    ]);

    let truncated_suffix = b"\x7c\x22\x13\0\x03\0\x03\0K:Xz\0\0\0\0\0\0\x04\x40\x02\0a";
    assert!(matches!(run(&table, &mut host, truncated_suffix), Err(VmError::Raw("parameter"))));
    assert_eq!(host.calls.len(), 2);
}

#[test]
fn classic_numeric_expression_keeps_the_strict_and_lenient_text_result_rules() {
    let table = table();
    // Set a numeric variable to the result of GetINIString.
    let script = b"\x15\0\x12\0s\x01\0\x0d\0 X\x7b\x22\x07\0\x01\0\x03\0K:X";
    let mut host = HostState { value: Value::Num(17.0), ..Default::default() };
    assert!(matches!(run(&table, &mut host, script), Err(VmError::Type(_))));
    assert_eq!(host.value, Value::Num(17.0));
    assert!(host.skips.is_empty());

    run_with(&table, &mut host, script, false).unwrap();
    assert_eq!(host.value, Value::ZERO);
    assert_eq!(host.skips.len(), 1);
    assert_eq!(host.call_names, ["getinistring", "getinistring"]);
}

#[test]
fn unsupported_classic_axis_payload_stays_raw_and_does_not_dispatch() {
    let table = table();
    let mut host = HostState::default();
    let bytes = b"\xdb\x28\x03\0\x01\0X"; // GetActorTiltAngle with an untagged axis.
    assert_eq!(table.ext_name(0x28DB), Some("GetActorTiltAngle"));
    let report = fnv_script::decode(bytes, &table).report;
    assert_eq!(report.raw_args, 1);
    assert!(matches!(run(&table, &mut host, bytes), Err(VmError::UnknownOpcode(0x28DB))));
    assert!(host.calls.is_empty());
}

#[test]
fn classic_extender_params_of_unplaceable_kinds_stay_raw_and_do_not_dispatch() {
    let table = table();
    // Catalogue examples, one per kind the catalogue cannot place: GetAttackDamage
    // (`unknown`), ActorHasEffect (`other`), Ar_Copy (`array`), DebugPrintVar
    // (`variable`). Each takes that single param, encoded here as one raw byte
    // after the one-operand parameter block, as in the axis case above.
    let cases: [(u16, &str); 4] = [
        (0x140F, "GetAttackDamage"),
        (0x2321, "ActorHasEffect"),
        (0x1560, "Ar_Copy"),
        (0x165C, "DebugPrintVar"),
    ];
    for (opcode, name) in cases {
        let mut host = HostState::default();
        let mut bytes = opcode.to_le_bytes().to_vec();
        bytes.extend_from_slice(b"\x03\0\x01\0X");
        assert_eq!(table.ext_name(opcode), Some(name), "{name}");
        let report = fnv_script::decode(&bytes, &table).report;
        assert_eq!(report.raw_args, 1, "{name}");
        assert!(
            matches!(run(&table, &mut host, &bytes), Err(VmError::UnknownOpcode(op)) if op == opcode),
            "{name}"
        );
        assert!(host.calls.is_empty(), "{name}");
        assert!(host.call_names.is_empty(), "{name}");
    }
}

#[test]
fn classic_extender_parameters_and_receivers_keep_the_vm_admission_rules() {
    let table = table();
    let mut host = HostState::default();
    let malformed = b"\x28\x31\x05\0\x01\0\x09\0A";
    assert!(matches!(run(&table, &mut host, malformed), Err(VmError::Raw("parameter"))));

    let on = b"\x1c\0\x01\0\x28\x31\x0d\0\x01\0\x09\0TestLight";
    assert!(matches!(run(&table, &mut host, on), Err(VmError::Host(_))));
    host.refs.push(0);
    run(&table, &mut host, on).unwrap();
    assert!(host.calls.is_empty());
    assert_eq!(host.no_ref_calls, ["editoridtoformid"]);

    host.refs[0] = 0x14;
    run(&table, &mut host, on).unwrap();
    assert_eq!(host.calls, [(Some(Value::Ref(0x14)), vec![XVal::Str("TestLight".into())])]);
}

#[test]
fn classic_extender_errors_recover_in_lenient_mode_and_propagate_in_strict_mode() {
    let table = table();
    // Standalone EditorIDToFormID call followed by `Set var to GetGameLoaded`.
    let script = b"\x28\x31\x0d\0\x01\0\x09\0TestLight\x15\0\x0b\0s\x01\0\x06\0 X\xac\x14\0\0";

    let mut strict_host = HostState { fail_ext: true, ..Default::default() };
    assert!(matches!(run_with(&table, &mut strict_host, script, true), Err(VmError::Host(_))));
    assert!(!strict_host.loaded);
    assert!(strict_host.skips.is_empty());

    let mut lenient_host = HostState { fail_ext: true, ..Default::default() };
    run_with(&table, &mut lenient_host, script, false).unwrap();
    assert_eq!(lenient_host.skips.len(), 1);
    assert!(lenient_host.loaded);
    assert_eq!(lenient_host.value, Value::Num(1.0));
}

#[test]
fn shipped_begin_function_decodes_and_dispatches_set_ui_string_with_crlf() {
    let table = table();
    let mut host = HostState::default();

    let s = |text: &str| {
        let mut out = (text.len() as u16).to_le_bytes().to_vec();
        out.extend_from_slice(text.as_bytes());
        out
    };
    let st = |opcode: u16, body: &[u8]| {
        let mut out = opcode.to_le_bytes().to_vec();
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(body);
        out
    };
    let mut set_str_body = 2u16.to_le_bytes().to_vec();
    set_str_body.extend_from_slice(&s("ExampleMenu/Panel/Tip/string"));
    set_str_body.extend_from_slice(&s("Line one.\r\n"));
    let set_str = st(0x14A6, &set_str_body);

    let mut set_flt_body = 2u16.to_le_bytes().to_vec();
    set_flt_body.extend_from_slice(&s("ExampleMenu/Panel/Opt/value"));
    set_flt_body.push(b'z');
    set_flt_body.extend_from_slice(&3.5f64.to_le_bytes());
    let set_flt = st(0x14A5, &set_flt_body);

    let end = st(0x0011, &[]);
    let block_len = (set_str.len() + set_flt.len() + end.len()) as u32;
    let mut begin_body = 0x000Du16.to_le_bytes().to_vec();
    begin_body.extend_from_slice(&block_len.to_le_bytes());
    begin_body.extend_from_slice(&[1, 2, 1, 0, 1, 2, 0, 1, 0]);
    let mut script = st(0x001D, &[]);
    script.extend_from_slice(&st(0x0010, &begin_body));
    script.extend_from_slice(&set_str);
    script.extend_from_slice(&set_flt);
    script.extend_from_slice(&end);

    let decoded = fnv_script::decode(&script, &table);
    assert_eq!(decoded.report.raw_total(), 0, "{:?}", decoded.report.issues);
    assert_eq!(decoded.program.blocks.len(), 1);
    assert_eq!(decoded.program.blocks[0].event, fnv_script::ir::FUNCTION_BLOCK);
    assert_eq!(decoded.program.blocks[0].params.as_ref().map(Vec::len), Some(2));

    let mut vm = Vm::new(&table, &mut host, RunOpts { strict: true, ..RunOpts::default() });
    vm.run(&decoded.program.blocks[0].body).unwrap();
    assert_eq!(host.call_names, ["setuistring", "setuifloat"]);
    assert_eq!(
        host.calls,
        [
            (None, vec![XVal::Str("ExampleMenu/Panel/Tip/string".into()), XVal::Str("Line one.\r\n".into())]),
            (None, vec![XVal::Str("ExampleMenu/Panel/Opt/value".into()), XVal::Num(3.5)]),
        ]
    );
}

#[test]
fn project_ui_tile_classic_0x2925_decodes_dispatches_handles_null_ref_and_rejects_malformed_payload() {
    let table = table();
    assert_eq!(table.ext_name(0x2925), Some("ProjectUITile"));
    assert_eq!(table.by_name("ProjectUITile"), None, "remains an extender opcode, not a vanilla numbered function");

    let push_str = |buf: &mut Vec<u8>, text: &str| {
        buf.extend_from_slice(&(text.len() as u16).to_le_bytes());
        buf.extend_from_slice(text.as_bytes());
    };
    let push_int = |buf: &mut Vec<u8>, v: i32| {
        buf.push(b'n');
        buf.extend_from_slice(&v.to_le_bytes());
    };
    let push_flt = |buf: &mut Vec<u8>, v: f64| {
        buf.push(b'z');
        buf.extend_from_slice(&v.to_le_bytes());
    };
    let make_body = |src: &str, block: &str, x: i32, y: f64, w: i32, h: i32| {
        let mut body = 6u16.to_le_bytes().to_vec();
        push_str(&mut body, src);
        push_str(&mut body, block);
        push_int(&mut body, x);
        push_flt(&mut body, y);
        push_int(&mut body, w);
        push_int(&mut body, h);
        body
    };
    let make_stmt = |opcode: u16, body: &[u8]| {
        let mut out = opcode.to_le_bytes().to_vec();
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(body);
        out
    };

    // 1. Explicit receiver (0x001C ref slot 1) + statement opcode 0x2925.
    let valid_body = make_body("SynthMenu/Panel", "display:0", 16, 32.5, 256, 128);
    let mut explicit = vec![0x1C, 0x00, 0x01, 0x00];
    explicit.extend_from_slice(&make_stmt(0x2925, &valid_body));

    let decoded = fnv_script::decode(&explicit, &table);
    assert_eq!(decoded.report.raw_total(), 0, "{:?}", decoded.report.issues);

    let mut host = HostState { refs: vec![0x14], ..Default::default() };
    run(&table, &mut host, &explicit).unwrap();
    assert_eq!(host.call_names, ["projectuitile"]);
    assert_eq!(
        host.calls,
        [(
            Some(Value::Ref(0x14)),
            vec![
                XVal::Str("SynthMenu/Panel".into()),
                XVal::Str("display:0".into()),
                XVal::Num(16.0),
                XVal::Num(32.5),
                XVal::Num(256.0),
                XVal::Num(128.0),
            ],
        )]
    );

    // 2. Implicit receiver with 1x1 withdrawal payload.
    let withdraw = make_stmt(0x2925, &make_body("SynthMenu/Panel", "display:0", -100, -100.0, 1, 1));
    run(&table, &mut host, &withdraw).unwrap();
    assert_eq!(host.call_names.len(), 2);
    assert_eq!(
        host.calls[1],
        (
            None,
            vec![
                XVal::Str("SynthMenu/Panel".into()),
                XVal::Str("display:0".into()),
                XVal::Num(-100.0),
                XVal::Num(-100.0),
                XVal::Num(1.0),
                XVal::Num(1.0),
            ],
        )
    );

    // 3. Classic numeric Set expression form (`X 0x2925 ...`) reading a local variable operand.
    let mut expr_body = 6u16.to_le_bytes().to_vec();
    push_str(&mut expr_body, "SynthMenu/Panel");
    push_str(&mut expr_body, "display:0");
    expr_body.extend_from_slice(&[b'f', 0x01, 0x00]); // local var 1
    push_flt(&mut expr_body, 12.0);
    push_int(&mut expr_body, 64);
    push_int(&mut expr_body, 64);
    let mut expr = vec![b' ', b'X', 0x25, 0x29];
    expr.extend_from_slice(&(expr_body.len() as u16).to_le_bytes());
    expr.extend_from_slice(&expr_body);
    let mut set_body = vec![b'f', 0x01, 0x00];
    set_body.extend_from_slice(&(expr.len() as u16).to_le_bytes());
    set_body.extend_from_slice(&expr);
    let set_stmt = make_stmt(0x0015, &set_body);

    let mut expr_host = HostState { value: Value::Num(42.0), ..Default::default() };
    run(&table, &mut expr_host, &set_stmt).unwrap();
    assert_eq!(expr_host.value, Value::Num(0.0));
    assert_eq!(expr_host.call_names, ["projectuitile"]);
    assert_eq!(expr_host.calls[0].1[2], XVal::Num(42.0));

    // 4. Null explicit receiver (ref slot 1 == 0) does not abort or dispatch; records no_reference_call.
    let mut null_host = HostState { refs: vec![0], ..Default::default() };
    run(&table, &mut null_host, &explicit).unwrap();
    assert!(null_host.calls.is_empty());
    assert_eq!(null_host.no_ref_calls, ["projectuitile"]);

    // 5. Truncated/malformed 0x2925 parameter payload refuses execution without dispatching.
    let truncated_body = &valid_body[..valid_body.len() - 3];
    let malformed = make_stmt(0x2925, truncated_body);
    let mut bad_host = HostState::default();
    assert!(matches!(run(&table, &mut bad_host, &malformed), Err(VmError::Raw("parameter"))));
    assert!(bad_host.calls.is_empty());
}
