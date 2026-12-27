//! nvf-base stays below nvf-play and off wasmtime (#9334): nothing it depends on, at any
//! depth, is `nvf-play`, `nvforever`, `fnv-codemod` or a `wasmtime` crate. Read from the
//! engine workspace's lock file, which names every package's dependencies.

use std::collections::{BTreeMap, BTreeSet};

/// Each package of the lock file with the names of its dependencies.
fn packages(lock: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name = String::new();
    let mut in_deps = false;
    for line in lock.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            in_deps = false;
        } else if let Some(n) = line.strip_prefix("name = \"") {
            name = n.trim_end_matches('"').to_owned();
            out.entry(name.clone()).or_default();
        } else if line == "dependencies = [" {
            in_deps = true;
        } else if line == "]" {
            in_deps = false;
        } else if in_deps {
            // `"name"`, `"name version"` or `"name version (source)"`.
            let dep = line.trim_matches(|c| c == '"' || c == ',').split(' ').next().unwrap_or_default();
            out.entry(name.clone()).or_default().push(dep.to_owned());
        }
    }
    out
}

fn reachable(packages: &BTreeMap<String, Vec<String>>, from: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut todo = vec![from.to_owned()];
    while let Some(p) = todo.pop() {
        for dep in packages.get(&p).into_iter().flatten() {
            if seen.insert(dep.clone()) {
                todo.push(dep.clone());
            }
        }
    }
    seen
}

#[test]
fn nothing_under_nvf_base_is_the_game_above_it_or_wasmtime() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock")).unwrap();
    let packages = packages(&lock);
    assert!(packages.contains_key("nvf-base") && packages.contains_key("nvf-play"), "the lock file was not read");
    let under = reachable(&packages, "nvf-base");
    assert!(under.contains("fnv-game") && under.contains("bevy"), "the dependencies were not read: {under:?}");
    let above: Vec<&String> = under.iter().filter(|n| matches!(n.as_str(), "nvf-play" | "nvforever" | "fnv-codemod") || n.starts_with("wasmtime")).collect();
    assert!(above.is_empty(), "nvf-base depends on {above:?}");
    // The reader does see such a dependency where there is one.
    assert!(reachable(&packages, "nvf-play").contains("fnv-codemod"));
}
