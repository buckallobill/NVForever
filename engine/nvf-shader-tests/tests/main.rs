//! nvf-shader-tests's integration tests, built as one test binary (`autotests = false` in Cargo.toml).
//! One binary instead of one per file: `tests/support`, `naga`, `wesl`, and `bevy_shader`
//! are compiled and linked once, not once per file. Each file stays a module of its own; run one with
//! `cargo test -p nvf-shader-tests --test main <file>::`.
//!
//! `build.rs` auto-discovers every `tests/*.rs` not listed as its own `[[test]]` binary in
//! `Cargo.toml` so adding a new test file requires zero edits here (zero merge conflicts!).

mod legacy_pbr_hooks;
mod support;

include!(concat!(env!("OUT_DIR"), "/generated_integration_tests.rs"));
include_discovered_integration_tests!();

#[test]
fn every_test_file_is_built() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let generated =
        std::fs::read_to_string(concat!(env!("OUT_DIR"), "/generated_integration_tests.rs"))
            .unwrap();
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    let mods: Vec<&str> = generated
        .lines()
        .filter_map(|l| l.trim().strip_prefix("mod ")?.strip_suffix(';'))
        .collect();
    let own: Vec<&str> = manifest
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("path = \"tests/")?
                .strip_suffix(".rs\"")
        })
        .collect();
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(dir.join("tests")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|x| x != "rs") {
            continue;
        }
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        if stem == "main" {
            continue;
        }
        match (mods.contains(&stem.as_str()), own.contains(&stem.as_str())) {
            (false, false) => problems.push(format!(
                "tests/{stem}.rs was not discovered by build.rs or listed as [[test]]"
            )),
            (true, true) => problems.push(format!(
                "tests/{stem}.rs is built twice: in generated_integration_tests.rs and as a [[test]]"
            )),
            _ => {}
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
