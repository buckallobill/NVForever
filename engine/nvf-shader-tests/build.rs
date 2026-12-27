//! Auto-discovers integration test modules in `tests/*.rs` for `tests/main.rs` so
//! contributors can drop a new `tests/<feature>.rs` file with zero merge conflicts in
//! `tests/main.rs`, while Cargo links all shader checks (and `tests/support/mod.rs`)
//! into one `main` binary (`autotests = false`).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=tests");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let manifest = fs::read_to_string(manifest_dir.join("Cargo.toml")).unwrap();
    let mut own: BTreeSet<String> = manifest
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("path = \"tests/")?
                .strip_suffix(".rs\"")
        })
        .map(str::to_owned)
        .collect();
    own.insert("main".to_owned());

    let tests_dir = manifest_dir.join("tests");
    let mut stems = Vec::new();
    for entry in fs::read_dir(&tests_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        if !own.contains(&stem) {
            stems.push(stem);
        }
    }
    stems.sort();

    let mut out =
        String::from("macro_rules! include_discovered_integration_tests {\n    () => {\n");
    for stem in &stems {
        out.push_str(&format!("        mod {stem};\n"));
    }
    out.push_str("    };\n}\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out_dir.join("generated_integration_tests.rs"), out).unwrap();
}
