use super::*;
use std::cell::Cell;

#[test]
fn watch_detects_source_and_manifest_changes_and_ignores_build_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("codemod.toml");
    fs::write(
        &manifest,
        include_str!("../../../../examples/codemods/hello/codemod.toml"),
    )
    .unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let source = root.join("src/lib.rs");
    fs::write(&source, "source").unwrap();
    let before = fingerprint(root).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/output"), "build output").unwrap();
    fs::write(root.join("mod.wasm"), "published component").unwrap();
    assert_eq!(before, fingerprint(root).unwrap());
    fs::write(&source, "changed source").unwrap();
    let after_source = fingerprint(root).unwrap();
    assert_ne!(before, after_source);
    fs::write(
        &manifest,
        fs::read_to_string(&manifest).unwrap() + "\n# updated",
    )
    .unwrap();
    assert_ne!(after_source, fingerprint(root).unwrap());

    let calls = Cell::new(0);
    let result = rebuild(root, |folder| {
        assert_eq!(folder, root);
        calls.set(calls.get() + 1);
        Ok(json!({"id": "hello"}))
    })
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(result["reload"]["id"], "hello");
    assert!(rebuild(root, |_| anyhow::bail!("build failed")).is_err());
}
