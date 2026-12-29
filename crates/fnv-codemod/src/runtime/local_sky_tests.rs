use super::{
    gameplay_tests::WorldFixture,
    ownership::{NullScopeAdapter, RetireReason, ScopeState},
    tests::host,
};
use crate::{
    local_sky::{LocalSky, LocalSkyRequest},
    modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind},
    Package,
};
use std::fs;

#[test]
fn local_sky_luau_round_trip() {
    for api in ["0.3", "0.3.1", "0.4"] {
        exercise_local_sky(api);
    }
}

fn exercise_local_sky(api: &str) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        format!(
            r#"id = "local-sky-test"
name = "Local sky test"
version = "1.0.0"
api = "{api}"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Local sky test"
permissions = ["weather.write", "interop.call", "interop.export"]
script-permissions = ["weather.write", "interop.call", "interop.export"]
function-prefix = "Sky_"
"#
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    assert(type(mod_interop.call_mod) == "function")
    assert(mod_interop.call_mod(":local-sky", "available", "") == "ok")
    assert(local_sky.available())
    assert(mod_interop.export_function("try_change", "test rollback"))
    assert(local_sky.set_hour(12, true))
    assert(local_sky.set_hour(12, true))
    local ok, err = local_sky.set_hour(-0.1)
    assert(ok == nil and err and err.code == "invalid-arg")
    ok, err = local_sky.set_hour(24)
    assert(ok == nil and err and err.code == "invalid-arg")
    ok, err = local_sky.set_hour(0 / 0)
    assert(ok == nil and err and err.code == "invalid-arg")
    ok, err = local_sky.set_hour(math.huge)
    assert(ok == nil and err and err.code == "invalid-arg")
    ok, err = local_sky.set_hour(-math.huge)
    assert(ok == nil and err and err.code == "invalid-arg")
end

function on_interop_call(caller, name, payload)
    assert(name == "try_change")
    if payload == "clear" then
        assert(local_sky.clear())
        return "cleared"
    end
    assert(local_sky.set_hour(6.5, false))
    if payload == "fail" then return nil, "intentional sky rollback" end
    return "committed"
end
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let local_sky = LocalSky::default();
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    h.set_local_sky(local_sky.clone()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(
        local_sky.active(),
        Some(LocalSkyRequest {
            hour: 12.0,
            hold_clock: true,
        })
    );
    assert!(local_sky.holds_clock_with(false));
    assert!(!local_sky.holds_clock_with(true));

    let mut invoke = |payload: &[u8]| {
        h.invoke_interop_call(
            "test-caller".into(),
            "local-sky-test".into(),
            "try_change".into(),
            payload.to_vec(),
            super::FRAME_FUEL,
            Some(&mut game),
        )
        .0
    };
    let err = invoke(b"fail").unwrap_err();
    assert_eq!(err.message, "intentional sky rollback");
    assert_eq!(
        local_sky.active(),
        Some(LocalSkyRequest {
            hour: 12.0,
            hold_clock: true,
        })
    );
    assert_eq!(invoke(b"ok").unwrap(), b"committed");
    assert_eq!(
        local_sky.active(),
        Some(LocalSkyRequest {
            hour: 6.5,
            hold_clock: false,
        })
    );
    assert!(!local_sky.holds_clock_with(false));
    assert_eq!(invoke(b"clear").unwrap(), b"cleared");
    assert_eq!(local_sky.active(), None);

    assert_eq!(invoke(b"ok").unwrap(), b"committed");
    assert!(local_sky.active().is_some());
    h.shutdown_in_game(&mut game);
    assert_eq!(local_sky.active(), None);
}

#[test]
fn local_sky_transport_requires_both_permissions() {
    check_denied("interop.call", "weather.write");
    check_denied("weather.write", "interop.call");
}

fn check_denied(granted: &str, missing: &str) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        format!(
            r#"id = "local-sky-denied"
name = "Local sky denied"
version = "1.0.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Permission test"
permissions = ["{granted}"]
function-prefix = "DenySky_"
"#
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    assert(local_sky == nil)
    local result, err = mod_interop.call_mod(":local-sky", "set", '{"hour":12}')
    assert(result == nil and err and string.find(err.message, "MISSING", 1, true))
end
"#
        .replace("MISSING", missing),
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let local_sky = LocalSky::default();
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    h.set_local_sky(local_sky.clone()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(local_sky.active(), None);
}

#[test]
fn local_sky_ownership_two_owners_and_clock_hold() {
    let mut scope = ScopeState::new(Box::new(NullScopeAdapter));
    let sky = LocalSky::default();
    let owner = |id: &'static str| {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    };
    let a = owner("one");
    let b = owner("two");
    scope.register(&a);
    scope.begin(&a);
    assert!(scope.local_sky_request(&a, "available", b"").is_err());
    scope.local_sky = Some(sky.clone());
    scope.register(&b);

    for bad in [
        r#"{"hour":-1}"#,
        r#"{"hour":24}"#,
        r#"{"hour":25,"hold_clock":true}"#,
        r#"{"hour":12,"extra":1}"#,
        "bad",
    ] {
        assert!(scope.local_sky_request(&a, "set", bad.as_bytes()).is_err());
    }
    assert!(scope.local_sky_request(&a, "clear", b"x").is_err());

    scope
        .local_sky_request(&a, "set", br#"{"hour":12,"hold_clock":true}"#)
        .unwrap();
    scope.commit(&a);
    assert_eq!(
        sky.active(),
        Some(LocalSkyRequest {
            hour: 12.0,
            hold_clock: true,
        })
    );
    assert!(sky.holds_clock_with(false));
    assert!(!sky.holds_clock_with(true));

    // Second owner wins while active; rolling back its clear leaves it winning.
    scope.begin(&b);
    scope
        .local_sky_request(&b, "set", br#"{"hour":18.5,"hold_clock":false}"#)
        .unwrap();
    scope.commit(&b);
    assert_eq!(
        sky.active(),
        Some(LocalSkyRequest {
            hour: 18.5,
            hold_clock: false,
        })
    );
    assert!(sky.holds_clock_with(false));
    assert!(!sky.holds_clock_with(true));

    scope.begin(&b);
    scope.local_sky_request(&b, "clear", b"").unwrap();
    scope.rollback(&b);
    assert_eq!(sky.active().unwrap().hour, 18.5);

    // When the second owner clears, the first owner's request applies again.
    scope.begin(&b);
    scope.local_sky_request(&b, "clear", b"").unwrap();
    scope.commit(&b);
    assert_eq!(
        sky.active(),
        Some(LocalSkyRequest {
            hour: 12.0,
            hold_clock: true,
        })
    );

    // Retirement cleans up both the hour override and the clock hold.
    assert!(scope.retire_owner(&a, RetireReason::Restore));
    assert_eq!(sky.active(), None);
    assert!(!sky.holds_clock_with(false));
}
