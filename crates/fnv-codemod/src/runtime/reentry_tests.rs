use super::gameplay_tests::WorldFixture;
use super::tests::{host, MANIFEST};
use super::*;
use fnv_game::{
    functions::codemod::{ParamKind, Signature},
    game::RunCtx,
};

fn guest(next: Option<&str>) -> Vec<u8> {
    let name = next.unwrap_or_default();
    let body = if next.is_some() {
        format!(
            "i32.const 64 i32.const {} i32.const 0 i32.const 0 i32.const 0 i32.const 0 i32.const 2048 call $call
             i32.const 2048 i32.load8_u
             if
                i32.const 1024 i32.const 0 i32.store8
                i32.const 1032 i32.const 1 i32.store8
                i32.const 1040 i32.const 2056 i32.load8_u i32.const 100 i32.add i32.store
             else
                i32.const 1024 i32.const 2048 i32.const 24 memory.copy
             end",
            name.len(),
        )
    } else {
        "i32.const 1032 i32.const 1 i32.store8 i32.const 1040 i32.const 8 i32.store".into()
    };
    wat::parse_str(format!(r#"
      (component
        (import "nvforever:api/types@0.1.0" (instance $types
          (type $val (variant (case "none") (case "int" s32) (case "number" f64) (case "form" u32) (case "text" string)))
          (export "value" (type (eq $val)))
          (type $code (enum "not-found" "wrong-type" "not-loaded" "invalid-arg" "denied" "wrong-stage" "failed"))
          (export "error-code" (type $export-code (eq $code)))
          (type $err (record (field "code" $export-code) (field "message" string)))
          (export "error" (type (eq $err)))))
        (alias export $types "value" (type $value))
        (alias export $types "error" (type $error))
        (import "nvforever:api/script@0.1.0" (instance $script
          (export "call" (func (param "name" string) (param "on" (option u32))
            (param "args" (list $value)) (result (result $value (error $error)))))))
        (alias export $script "call" (func $script-call))
        (core module $abi
          (memory (export "mem") 1)
          (global $next (mut i32) (i32.const 4096))
          (func (export "realloc") (param i32 i32 i32) (param $n i32) (result i32)
            global.get $next global.get $next local.get $n i32.add i32.const 7 i32.add i32.const -8 i32.and global.set $next))
        (core instance $abi-inst (instantiate $abi))
        (alias core export $abi-inst "mem" (core memory $memory))
        (alias core export $abi-inst "realloc" (core func $realloc))
        (core func $call (canon lower (func $script-call) (memory $memory) (realloc $realloc)))
        (core module $guest
          (import "abi" "mem" (memory 1))
          (import "abi" "call" (func $call (param i32 i32 i32 i32 i32 i32 i32)))
          (data (i32.const 64) "{name}")
          (func (export "init") (result i32) i32.const 0)
          (func (export "config") (param i32 i32))
          (func (export "visual") (param f32))
          (func (export "shutdown"))
          (func (export "dispatch") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
            {body} i32.const 1024))
        (core instance $imports (export "mem" (memory $memory)) (export "call" (func $call)))
        (core instance $guest-inst (instantiate $guest (with "abi" (instance $imports))))
        (type $ctx (record (field "calling-ref" (option u32)) (field "self-ref" (option u32)) (field "unit" string)))
        (export $named-ctx "call-ctx" (type $ctx))
        (func (export "init") (result (result (error string)))
          (canon lift (core func $guest-inst "init") (memory $memory)))
        (func (export "on-config-changed") (param "key" string)
          (canon lift (core func $guest-inst "config") (memory $memory) (realloc $realloc)))
        (func (export "on-visual-tick") (param "dt" f32)
          (canon lift (core func $guest-inst "visual")))
        (func (export "on-shutdown") (canon lift (core func $guest-inst "shutdown")))
        (func (export "call-function")
          (param "id" u32) (param "args" (list $value)) (param "ctx" $named-ctx)
          (result (result $value (error string)))
          (canon lift (core func $guest-inst "dispatch") (memory $memory) (realloc $realloc))))
    "#)).unwrap()
}

fn run_chain(names: &[&str], next: impl Fn(usize) -> Option<String>) -> XVal {
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = host();
    for (i, name) in names.iter().enumerate() {
        let manifest = format!(
            "{}\npermissions = [\"game.write\"]",
            MANIFEST.replace("\"hello\"", &format!("\"mod-{i}\""))
        );
        host.load_in_game(
            &Manifest::parse(&manifest).unwrap(),
            &guest(next(i).as_deref()),
            &mut game,
        )
        .unwrap();
        host.registry
            .register(
                &game.data.table,
                i,
                "Hello_",
                name,
                Signature {
                    params: vec![],
                    returns: ParamKind::Int,
                },
            )
            .unwrap();
    }
    Host::attach_to_game(Arc::new(Mutex::new(host)), &mut game);
    game.run_function(
        &XVal::Str(names[0].into()),
        None,
        vec![],
        None,
        RunCtx::default(),
    )
    .unwrap()
}

#[test]
fn script_call_allows_eight_distinct_mods_and_denies_a_ninth() {
    let names: Vec<_> = (0..9).map(|i| format!("Hello_{i}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    assert_eq!(
        run_chain(&names[..8], |i| names[..8]
            .get(i + 1)
            .map(|name| name.to_string())),
        XVal::Num(8.0)
    );
    assert_eq!(
        run_chain(&names, |i| names.get(i + 1).map(|name| name.to_string())),
        XVal::Num(104.0)
    );
}

#[test]
fn script_call_denies_reentering_the_current_store() {
    assert_eq!(
        run_chain(&["Hello_A"], |_| Some("hello_a".into())),
        XVal::Num(104.0)
    );
}

#[test]
fn panicking_host_import_disables_only_the_calling_mod() {
    let mut host = host();
    host.linker
        .root()
        .func_wrap_async("test-panic", |store, ()| {
            let bridge = store.data().bridge.clone();
            Box::new(async move {
                bridge
                    .request(|_, _| panic!("synthetic host operation fault"))
                    .await;
                Ok(())
            })
        })
        .unwrap();
    let bad = wat::parse_str(
        r#"
      (component
        (import "test-panic" (func $panic))
        (core func $lower (canon lower (func $panic)))
        (core module $guest
          (import "host" "panic" (func $panic))
          (memory (export "mem") 1)
          (func (export "init") (result i32) i32.const 0)
          (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256)
          (func (export "config") (param i32 i32) call $panic)
          (func (export "visual") (param f32))
          (func (export "shutdown")))
        (core instance $host (export "panic" (func $lower)))
        (core instance $guest-inst (instantiate $guest (with "host" (instance $host))))
        (alias core export $guest-inst "mem" (core memory $memory))
        (alias core export $guest-inst "realloc" (core func $realloc))
        (func (export "init") (result (result (error string)))
          (canon lift (core func $guest-inst "init") (memory $memory)))
        (func (export "on-config-changed") (param "key" string)
          (canon lift (core func $guest-inst "config") (memory $memory) (realloc $realloc)))
        (func (export "on-visual-tick") (param "dt" f32)
          (canon lift (core func $guest-inst "visual")))
        (func (export "on-shutdown") (canon lift (core func $guest-inst "shutdown"))))
    "#,
    )
    .unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load(
        &Manifest::parse(&MANIFEST.replace("\"hello\"", "\"bad\"")).unwrap(),
        &bad,
    )
    .unwrap();
    host.load(
        &Manifest::parse(&format!("{MANIFEST}\npermissions = [\"game.write\"]")).unwrap(),
        &guest(None),
    )
    .unwrap();
    host.registry
        .register(
            &game.data.table,
            1,
            "Hello_",
            "Hello_Safe",
            Signature {
                params: vec![],
                returns: ParamKind::Int,
            },
        )
        .unwrap();

    let host = Arc::new(Mutex::new(host));
    Host::attach_to_game(Arc::clone(&host), &mut game);
    {
        let mut host = host.lock().unwrap();
        let error = host.config_changed("bad", "x").unwrap_err();
        assert!(error.to_string().contains("host operation panicked"));
        assert!(host.call_stack.is_empty());
        assert!(host.mods[0].gameplay.is_none());
        assert!(host.snapshot().contains_key("bad"));
    }
    assert!(!host.is_poisoned());
    assert_eq!(
        game.run_function(
            &XVal::Str("Hello_Safe".into()),
            None,
            vec![],
            None,
            RunCtx::default(),
        )
        .unwrap(),
        XVal::Num(8.0)
    );
}
