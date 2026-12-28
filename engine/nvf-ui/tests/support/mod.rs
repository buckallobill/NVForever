//! Cargo.lock includes workspace dev edges as well as normal and build dependencies.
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

pub fn check(root: &str, required: &str, forbidden: &[&str]) {
    let graph = packages(include_str!("../../../Cargo.lock"));
    let deps = reachable(&graph, root);
    assert!(deps.contains(required), "missing expected {root} -> {required}");
    for name in deps {
        assert!(
            !forbidden.contains(&name.as_str()) && name != "wasmtime" && !name.starts_with("wasmtime-"),
            "{root} reaches {name}"
        );
    }
}
