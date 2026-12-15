use super::{gameplay_tests::WorldFixture, tests::host, Manifest, Package};

const COMPONENT: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v03-p3a/p3a_fixture.wasm");
const MANIFEST: &str = r#"
id = "reserved-net"
name = "Reserved Net"
version = "0.1.0"
api = "0.3"
authors = ["Test"]
license = "MIT"
description = "Reserved network test"
permissions = ["events"]
function-prefix = "ResNet_"
"#;

#[test]
fn reserved_net_is_rejected_at_wasm_import() {
    let manifest = Manifest::parse(&format!(
        "{MANIFEST}\nruntime = \"wasm\"\ncomponent = \"mod.wasm\""
    ))
    .unwrap();
    let result = host().prepare(&manifest, super::script_host::Source::Wasm(COMPONENT));
    let error = result.err().expect("callable coop-net import must be rejected");
    assert!(error.to_string().contains("coop-net"), "{error:#}");
    assert!(error.to_string().contains("reserved"), "{error:#}");
}

#[test]
fn reserved_net_is_unavailable_to_luau_with_local_events() {
    check_luau_local_events(MANIFEST);
}

#[test]
fn v031_reserved_net_is_unavailable_to_luau_with_local_events() {
    let manifest = MANIFEST.replace(r#"api = "0.3""#, r#"api = "0.3.1""#);
    let denied = manifest.replace(r#"["events"]"#, r#"["events", "net.sync"]"#);
    let error = Manifest::parse(&format!(
        "{denied}\nruntime = \"luau\"\nscripts = [\"mod.luau\"]"
    ))
    .unwrap_err();
    assert!(error.to_string().contains("reserved"), "{error:#}");
    check_luau_local_events(&manifest);
}

fn check_luau_local_events(manifest: &str) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("codemod.toml"),
        format!("{manifest}\nruntime = \"luau\"\nscripts = [\"mod.luau\"]"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("mod.luau"),
        r#"function on_init()
            assert(coop_net == nil)
            events_v03.subscribe("portal-traversed")
            assert(not pcall(events_v03.subscribe, "peer-left"))
        end"#,
    )
    .unwrap();
    let package = Package::open(dir.path()).unwrap();
    let mut host = host();
    host.load_package_in_game(&package, dir.path(), None, &mut WorldFixture::new().game()).unwrap();
}
