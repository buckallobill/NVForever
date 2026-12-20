//! The slot table (engine/vendor/README.md "Slots NVForever takes", #6214): no two of
//! NVForever's mesh view bindings, `MeshPipelineKey` flags, `MeshPipelineViewLayoutKey` flags
//! or sky material bindings share a number. Everything is read from the production sources,
//! not from a copy of the table: the flags from the vendored bevy_pbr `mesh.rs` and
//! `mesh_view_bindings.rs`, the bindings from the shaders that declare them and from
//! `SkyDisplay`'s attributes. Bevy's own `const_assert_eq!` in `mesh.rs` already stops the
//! flags from running into the packed fields and the base mesh key; this test stops two
//! features from taking the same number, which nothing else catches before a device rejects
//! the layout or two features read each other's texture.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn engine() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// A source file of the engine workspace, with `\n` line ends whatever the checkout's.
fn read(rel: &str) -> String {
    fs::read_to_string(engine().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}")).replace("\r\n", "\n")
}

/// The body of a `bitflags!` struct: from its header to the line that closes it.
fn bitflags_body<'a>(source: &'a str, header: &str) -> &'a str {
    let start = source.find(header).unwrap_or_else(|| panic!("`{header}` is not in the file")) + header.len();
    let rest = &source[start..];
    let end = rest.find("\n    }\n").unwrap_or_else(|| panic!("the end of `{header}`"));
    &rest[..end]
}

/// The single-bit flags of a `bitflags!` body (`const NAME = 1 << N;`), in file order.
fn single_bit_flags(body: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for line in body.lines() {
        let Some(decl) = line.trim().strip_prefix("const ") else { continue };
        let Some((name, value)) = decl.split_once('=') else { continue };
        let value = value.split(';').next().unwrap_or("").trim();
        let Some(bit) = value.strip_prefix("1 << ") else { continue };
        if let Ok(bit) = bit.trim().parse::<u32>() {
            out.push((name.trim().to_string(), bit));
        }
    }
    out
}

/// Every bit taken by more than one flag, with the flags' names.
fn shared_bits(flags: &[(String, u32)]) -> Vec<String> {
    let mut by_bit: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    for (name, bit) in flags {
        by_bit.entry(*bit).or_default().push(name);
    }
    by_bit
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(bit, names)| format!("bit {bit}: {}", names.join(", ")))
        .collect()
}

/// The `.wesl` and `.wgsl` files under `dir` (relative to the engine), sorted.
fn shader_files(dir: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(engine().join(dir)) else { return };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        let rel = path.strip_prefix(engine()).unwrap().to_string_lossy().replace('\\', "/");
        if path.is_dir() {
            shader_files(&rel, out);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("wesl" | "wgsl")) {
            out.push(PathBuf::from(rel));
        }
    }
}

/// The declarations `@group(<group>) @binding(N) var<...> name` of a shader: (N, name).
fn declarations(source: &str, group: &str) -> Vec<(u32, String)> {
    let marker = format!("@group({group})");
    let mut out = Vec::new();
    for line in source.lines() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find(&marker) {
            rest = rest[at + marker.len()..].trim_start();
            let Some(after) = rest.strip_prefix("@binding(") else { continue };
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            let Ok(binding) = digits.parse::<u32>() else { continue };
            let name = after
                .split_once("var")
                .map(|(_, v)| {
                    let v = v.trim_start();
                    let v = if v.starts_with('<') { v.split_once('>').map_or("", |(_, r)| r) } else { v };
                    v.trim_start().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<String>()
                })
                .unwrap_or_default();
            out.push((binding, name));
        }
    }
    out
}

#[test]
fn no_two_nvforever_slots_share_a_number() {
    let mut failures = Vec::new();

    // The pipeline key: NVForever's flags are named NVF_*, and every new one is LAST_FLAG,
    // which the packed fields start above (`MSAA_SHIFT_BITS`).
    let mesh = read("vendor/bevy_pbr/src/render/mesh.rs");
    let body = bitflags_body(&mesh, "pub struct MeshPipelineKey: u64 {");
    let key = single_bit_flags(body);
    assert!(key.iter().any(|(n, _)| n.starts_with("NVF_")), "no NVF_ flag found in MeshPipelineKey: {key:?}");
    for shared in shared_bits(&key) {
        failures.push(format!("MeshPipelineKey {shared}"));
    }
    let last = body
        .lines()
        .find_map(|l| l.trim().strip_prefix("const LAST_FLAG"))
        .and_then(|l| l.split("Self::").nth(1))
        .map(|l| l.split('.').next().unwrap_or("").trim().to_string())
        .expect("MeshPipelineKey::LAST_FLAG names a flag");
    let top = key.iter().max_by_key(|(_, b)| *b).unwrap();
    if top.0 != last {
        failures.push(format!(
            "MeshPipelineKey::LAST_FLAG is {last}, but the highest flag is {} (bit {}): the packed fields would overlap it",
            top.0, top.1
        ));
    }

    // The view layout key (u32, no packed fields).
    let view = read("vendor/bevy_pbr/src/render/mesh_view_bindings.rs");
    let layout = single_bit_flags(bitflags_body(&view, "pub struct MeshPipelineViewLayoutKey: u32 {"));
    assert!(layout.iter().any(|(n, _)| n.starts_with("NVF_")), "no NVF_ flag found in MeshPipelineViewLayoutKey: {layout:?}");
    for shared in shared_bits(&layout) {
        failures.push(format!("MeshPipelineViewLayoutKey {shared}"));
    }

    // Mesh view bindings (group 0). Bevy's own are the ones `mesh_view_bindings.wesl`
    // declares under other names than nvf_*; NVForever's are every group 0 declaration above
    // Bevy's highest in the shaders that draw meshes, and nvf_* in that file. One number,
    // one file: a shader that needs another feature's binding imports it from its file.
    let bevy_view_file = "vendor/bevy_pbr/src/render/mesh_view_bindings.wesl";
    let bevy_view = declarations(&read(bevy_view_file), "0");
    let bevy_numbers: BTreeSet<u32> =
        bevy_view.iter().filter(|(_, n)| !n.starts_with("nvf_")).map(|(b, _)| *b).collect();
    let bevy_top = *bevy_numbers.iter().max().expect("Bevy's mesh view bindings");
    let mut files = Vec::new();
    for dir in ["nvforever/src", "nvf-assets/src", "nvf-play/src", "nvf-rtgi-live/src", "vendor/bevy_pbr/src"] {
        shader_files(dir, &mut files);
    }
    let mut owners: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for file in &files {
        let rel = file.to_string_lossy().to_string();
        for (binding, name) in declarations(&read(&rel), "0") {
            let nvf_in_bevy_file = rel == bevy_view_file && name.starts_with("nvf_");
            if nvf_in_bevy_file && bevy_numbers.contains(&binding) {
                failures.push(format!("mesh view binding {binding}: {name} in {rel} takes one of Bevy's numbers"));
            }
            if binding > bevy_top || nvf_in_bevy_file {
                owners.entry(binding).or_default().insert(format!("{rel} ({name})"));
            }
        }
    }
    assert!(!owners.is_empty(), "no NVForever mesh view binding found above Bevy's {bevy_top}");
    for (binding, by) in &owners {
        let distinct: BTreeSet<&str> = by.iter().map(|o| o.split(" (").next().unwrap()).collect();
        if distinct.len() > 1 {
            failures.push(format!("mesh view binding {binding} is declared in more than one file: {by:?}"));
        }
    }

    // The sky material's extension bindings (group 3): the shader's and `SkyDisplay`'s.
    let sky_wesl = read("nvforever/src/sky.wesl");
    let mut sky: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (binding, name) in declarations(&sky_wesl, "constants::MATERIAL_BIND_GROUP") {
        sky.entry(binding).or_default().push(name);
    }
    assert!(!sky.is_empty(), "no sky material binding found in sky.wesl");
    for (binding, names) in &sky {
        if names.len() > 1 {
            failures.push(format!("sky material binding {binding} is declared more than once in sky.wesl: {names:?}"));
        }
    }
    let sky_rs = read("nvforever/src/sky.rs");
    let start = sky_rs.find("pub struct SkyDisplay {").expect("SkyDisplay in sky.rs");
    let display = &sky_rs[start..start + sky_rs[start..].find("\n}\n").expect("the end of SkyDisplay")];
    // `#[uniform(100)]`, `#[texture(101)]`, `#[sampler(102)]`, `#[storage(105, read_only)]`:
    // a texture and its sampler are two numbers, so any number taken twice is a clash.
    let mut kinds_by_binding: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for line in display.lines() {
        let Some(attr) = line.trim().strip_prefix("#[") else { continue };
        let Some((kind, args)) = attr.split_once('(') else { continue };
        let digits: String = args.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(binding) = digits.parse::<u32>() {
            kinds_by_binding.entry(binding).or_default().push(kind.trim().to_string());
        }
    }
    assert!(!kinds_by_binding.is_empty(), "no binding attribute found on SkyDisplay");
    for (binding, kinds) in kinds_by_binding {
        if kinds.len() > 1 {
            failures.push(format!("SkyDisplay binding {binding} is taken by {kinds:?}"));
        }
    }

    assert!(
        failures.is_empty(),
        "slots shared (give the newer feature the next free number in engine/vendor/README.md \"Slots NVForever takes\"):\n{}",
        failures.join("\n")
    );
}
