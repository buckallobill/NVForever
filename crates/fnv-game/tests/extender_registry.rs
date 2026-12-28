//! The ratchet on the registry of reachable extender functions (#7895).
//!
//! `crates/fnv-game/data/extender_registry.tsv` lists every extender name and alias of
//! the function catalogue (`schemas/script/functions.json`, family `extender`) that
//! reaches a handler, with its owner and manual implementation review
//! (`fnv_extender::nvse::extender_entries`). This test probes each catalogue name on an
//! empty game (`fnv_extender::nvse::probe_handler`), retrying
//! unresolved setters with arguments. It fails when:
//! - a listed name reaches no handler any more, or another owner (an implementation was
//!   dropped or moved: edit the list in the same change, so review sees it);
//! - a name reaches a handler and is not listed (a new implementation: add it);
//! - two dispatchers answer one name (only the first ever runs);
//! - the list is not sorted, repeats a name, names an unknown owner, or lists a name the
//!   catalogue no longer has.
//!
//! Regenerate names and owners, preserving reviews by name. Check the diff for
//! dropped commands and revisit the status of any command that changed owners.
//!
//! ```text
//! NVF_BLESS_EXTENDER_REGISTRY=1 cargo test --release --locked -p fnv-game --test extender_registry
//! ```

use fnv_esm::{LoadOrder, Schema};
use fnv_game::game::GameConfig;
use fnv_extender::nvse::{self, OWNER_CALL, OWNER_SCRIPT};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_script::vm::XVal;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const BLESS: &str = "NVF_BLESS_EXTENDER_REGISTRY";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn registry_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/extender_registry.tsv")
}

/// Every extender name and alias of the catalogue, lower case.
fn catalogue_names(catalogue: &serde_json::Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for row in catalogue["functions"].as_array().expect("functions") {
        if row["family"].as_str() != Some("extender") {
            continue;
        }
        let aliases = row["aliases"].as_array().into_iter().flatten().filter_map(|a| a.as_str());
        for n in row["name"].as_str().into_iter().chain(aliases) {
            names.insert(n.to_ascii_lowercase());
        }
    }
    names
}

const HEADER: &str = "\
# Reachable extender names and aliases from schemas/script/functions.json (#7895).
# Tab-separated columns: name, owner, status, note. See docs/design/extender-compat.md §5.1.
# Owner (a dispatcher of fnv_extender::nvse::NVSE_DISPATCHERS, `call`, or `script`)
# controls dispatch. Status and note record a manual review of this spelling.
# New names start as unreviewed with a dash for the note. Review changes of owner.
# Regenerate names and owners, preserving reviews by name, then inspect the diff:
#   NVF_BLESS_EXTENDER_REGISTRY=1 cargo test --release --locked -p fnv-game --test extender_registry
";

/// Only name and owner come from probing. Preserve the review even when a handler moves.
fn render(actual: &BTreeMap<&str, &str>, previous: &[nvse::ExtenderEntry]) -> String {
    let reviews: BTreeMap<_, _> = previous.iter().map(|e| (e.name, (e.status, e.note))).collect();
    assert_eq!(reviews.len(), previous.len(), "duplicate extender name, refusing to overwrite reviews");
    let mut text = HEADER.to_string();
    for (name, owner) in actual {
        let (status, note) = reviews.get(name).copied().unwrap_or((nvse::ExtenderStatus::Unreviewed, None));
        writeln!(text, "{name}\t{owner}\t{}\t{}", status.as_str(), note.unwrap_or("-")).unwrap();
    }
    text
}

#[test]
fn regenerating_preserves_reviews_and_defaults_new_names_to_unreviewed() {
    let old = nvse::ExtenderEntry {
        name: "moved",
        owner: OWNER_SCRIPT,
        status: nvse::ExtenderStatus::Partial,
        note: Some("Only the first slot works."),
    };
    let actual = BTreeMap::from([("moved", OWNER_CALL), ("new", OWNER_SCRIPT)]);
    let output = render(&actual, &[old]);
    assert_eq!(output.strip_prefix(HEADER).unwrap(), "moved\tcall\tpartial\tOnly the first slot works.\nnew\tscript\tunreviewed\t-\n");
}

#[test]
fn extender_registry_matches_what_the_code_answers() {
    let schemas = root().join("schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let catalogue: serde_json::Value = serde_json::from_str(fnv_script::table::FUNCTIONS_JSON).unwrap();
    let table = FunctionTable::builtin().unwrap();
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &catalogue, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

    // Validate the embedded rows before suppressing the panic hook or writing any file.
    let entries = nvse::extender_entries();

    // Probe every catalogue name; a handler that panics took the name (quietly here).
    let names = catalogue_names(&catalogue);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let probes: BTreeMap<String, nvse::HandlerProbe> = names.iter().map(|n| (n.clone(), nvse::probe_handler(&mut g, n))).collect();

    let actual: BTreeMap<&str, &str> = probes.iter().filter_map(|(n, p)| Some((n.as_str(), p.owner()?))).collect();
    let mut problems = Vec::new();
    for (name, probe) in &probes {
        if probe.dispatchers.len() > 1 {
            problems.push(format!("{name}: answered by {} dispatchers ({}); only the first runs: drop the others", probe.dispatchers.len(), probe.dispatchers.join(", ")));
        }
    }
    // `nvse::call` jumps to a name's dispatcher; the ordered walk would give the same
    // answer only while no earlier dispatcher answers the name with other arguments.
    let order: BTreeMap<&str, usize> = nvse::dispatcher_names().enumerate().map(|(i, n)| (n, i)).collect();
    let shapes: [&[XVal]; 5] = [
        &[XVal::Num(1.0)],
        &[XVal::Num(1.0), XVal::Num(2.0)],
        &[XVal::Str("someVar".into())],
        &[XVal::Ref(FormId::PLAYER_REF.0), XVal::Num(1.0)],
        &[XVal::Str("someVar".into()), XVal::Num(1.0), XVal::Ref(FormId::PLAYER_REF.0)],
    ];
    for (name, owner) in &actual {
        let Some(&at) = order.get(owner) else { continue };
        for args in shapes {
            let earlier: Vec<_> = nvse::answering_dispatchers(&mut g, name, args).into_iter().filter(|d| order[d] < at).collect();
            if !earlier.is_empty() {
                problems.push(format!("{name}: owned by {owner}, but the earlier {} answer it with {args:?}", earlier.join(", ")));
                break;
            }
        }
    }
    std::panic::set_hook(hook);

    if std::env::var_os(BLESS).is_some_and(|v| v == "1") {
        assert!(problems.is_empty(), "refusing to write an ambiguous registry:\n{}", problems.join("\n"));
        std::fs::write(registry_path(), render(&actual, entries)).unwrap();
        return;
    }

    // The file's own shape.
    let owners: BTreeSet<&str> = nvse::dispatcher_names().chain([OWNER_CALL, OWNER_SCRIPT]).collect();
    assert_eq!(owners.len(), nvse::dispatcher_names().count() + 2, "two dispatchers share a name, or one is named `call`/`script`");
    let listed = nvse::extender_registry();
    for pair in listed.windows(2) {
        if pair[0].0 >= pair[1].0 {
            problems.push(format!("not sorted, or listed twice: {} then {}", pair[0].0, pair[1].0));
        }
    }
    for (name, owner) in listed {
        if !owners.contains(owner) {
            problems.push(format!("{name}: unknown owner {owner}"));
        }
        if !names.contains(*name) {
            problems.push(format!("{name}: not an extender name or alias of functions.json any more: drop the line"));
        }
    }

    // The ratchet: what is listed still answers, with the same owner; what answers is listed.
    let listed: BTreeMap<&str, &str> = listed.iter().copied().collect();
    for (name, owner) in &listed {
        match actual.get(name) {
            None if names.contains(*name) => problems.push(format!("{name}: listed ({owner}) but reaches no handler now: an implementation was lost")),
            Some(now) if now != owner => problems.push(format!("{name}: listed as {owner}, answered by {now} now")),
            _ => {}
        }
    }
    for (name, owner) in &actual {
        if !listed.contains_key(name) {
            problems.push(format!("{name}: reaches a handler ({owner}) and is not listed: add `{name}\t{owner}\tunreviewed\t-`"));
        }
    }
    assert!(
        problems.is_empty(),
        "crates/fnv-game/data/extender_registry.tsv does not match the code ({} problems):\n{}\n\nAdding a function: add its line (or {BLESS}=1, \
         see this file's header). Removing one: edit the list in the same change.",
        problems.len(),
        problems.join("\n")
    );
}
