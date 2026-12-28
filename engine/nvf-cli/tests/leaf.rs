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
fn cli_is_a_leaf() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock")).unwrap();
    let graph = packages(&lock);
    assert_eq!(graph["nvf-cli"], ["clap"]);
    let deps = reachable(&graph, "nvf-cli");
    for name in ["bevy", "fnv-game", "nvf-base", "nvf-play", "nvforever"] {
        assert!(!deps.contains(name), "CLI depends on {name}");
    }
}
