//! Check the voice dependency boundary in the engine lock file.

use std::collections::{BTreeMap, BTreeSet};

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
            let dep = line
                .trim_matches(|c| c == '"' || c == ',')
                .split(' ')
                .next()
                .unwrap_or_default();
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
fn no_host() {
    let lock =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock")).unwrap();
    let packages = packages(&lock);
    assert!(
        packages.contains_key("nvf-coop-voice") && packages.contains_key("nvforever"),
        "the lock file was not read"
    );
    let under = reachable(&packages, "nvf-coop-voice");
    assert!(
        under.contains("opus-rs") && under.contains("nvf-play"),
        "the dependencies were not read: {under:?}"
    );
    assert!(
        !under.contains("nvforever"),
        "voice must stay independent of the host"
    );
    let play = reachable(&packages, "nvf-play");
    for forbidden in ["opus-rs", "nvf-coop-voice", "nvforever"] {
        assert!(!play.contains(forbidden), "nvf-play depends on {forbidden}");
    }
    assert!(
        reachable(&packages, "nvforever").contains("nvf-coop-voice"),
        "nvforever must sit above nvf-coop-voice"
    );
}
