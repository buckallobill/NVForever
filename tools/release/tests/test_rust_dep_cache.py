"""Tests for .github/scripts/rust_dep_cache.py: content-validated vendor dependency caching."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import time
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / ".github" / "scripts" / "rust_dep_cache.py"

spec = importlib.util.spec_from_file_location("rust_dep_cache", SCRIPT)
assert spec and spec.loader
rdc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rdc)

ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def write_file(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def make_fixture_repo(base: Path) -> Path:
    """Create a small dual-workspace repo mirroring NVForever's layout:
    - crates/shared_proj: cross-workspace project crate outside engine/ (must be pruned)
    - vendor/ext_vendor: root vendored crate (used by BOTH root & engine)
    - engine/vendor/patched_a: engine vendored crate with build.rs + data/table.txt
    - engine/vendor/patched_b: engine vendored crate with renamed `[lib] name = "custom_b_lib"`
    - engine/vendor/multi/sub_one & sub_two: multi-crate vendor unit (like engine/vendor/wgpu-ffx)
    - engine/app: workspace member depending on shared_proj, ext_vendor, patched_b, sub_one, sub_two
    """
    write_file(
        base / "Cargo.toml",
        '[workspace]\nresolver = "2"\nmembers = ["crates/shared_proj"]\n'
        'exclude = ["vendor/ext_vendor", "engine"]\n',
    )
    write_file(
        base / "crates" / "shared_proj" / "Cargo.toml",
        '[package]\nname = "shared_proj"\nversion = "0.1.0"\nedition = "2021"\n\n'
        '[dependencies]\next_vendor = { path = "../../vendor/ext_vendor" }\n',
    )
    write_file(
        base / "crates" / "shared_proj" / "src" / "lib.rs",
        "pub fn shared_val() -> u32 { 7 + ext_vendor::ext_val() - ext_vendor::ext_val() }\n",
    )

    write_file(
        base / "vendor" / "ext_vendor" / "Cargo.toml",
        '[package]\nname = "ext_vendor"\nversion = "0.1.0"\nedition = "2021"\n',
    )
    write_file(
        base / "vendor" / "ext_vendor" / "src" / "lib.rs",
        "pub fn ext_val() -> u32 { 11 }\n",
    )

    write_file(
        base / "engine" / "vendor" / "patched_a" / "Cargo.toml",
        '[package]\nname = "patched_a"\nversion = "0.1.0"\nedition = "2021"\n',
    )
    write_file(
        base / "engine" / "vendor" / "patched_a" / "data" / "table.txt",
        "ALPHA_V1",
    )
    write_file(
        base / "engine" / "vendor" / "patched_a" / "data" / "extra.txt",
        "EXTRA_PRESENT",
    )
    write_file(
        base / "engine" / "vendor" / "patched_a" / "build.rs",
        'use std::{env, fs, path::Path};\n'
        'fn main() {\n'
        '    println!("cargo:rerun-if-changed=data/table.txt");\n'
        '    println!("cargo:rerun-if-changed=data/extra.txt");\n'
        '    let data = fs::read_to_string("data/table.txt").unwrap();\n'
        '    let extra = fs::read_to_string("data/extra.txt").unwrap_or_else(|_| "MISSING".into());\n'
        '    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("gen.rs");\n'
        '    fs::write(out, format!("pub const TABLE: &str = {data:?};\\npub const EXTRA: &str = {extra:?};\\n")).unwrap();\n'
        '}\n',
    )
    write_file(
        base / "engine" / "vendor" / "patched_a" / "src" / "lib.rs",
        'include!(concat!(env!("OUT_DIR"), "/gen.rs"));\n'
        'pub fn code_ver() -> &\'static str { "RS_V1" }\n',
    )

    write_file(
        base / "engine" / "vendor" / "patched_b" / "Cargo.toml",
        '[package]\nname = "patched_b"\nversion = "0.1.0"\nedition = "2021"\n\n'
        '[lib]\nname = "custom_b_lib"\n\n'
        '[dependencies]\npatched_a = { path = "../patched_a" }\n',
    )
    write_file(
        base / "engine" / "vendor" / "patched_b" / "src" / "lib.rs",
        'pub fn combined() -> String { format!("{}:{}:{}", patched_a::code_ver(), patched_a::TABLE, patched_a::EXTRA) }\n',
    )

    write_file(
        base / "engine" / "vendor" / "multi" / "sub_one" / "Cargo.toml",
        '[package]\nname = "sub_one"\nversion = "0.1.0"\nedition = "2021"\n',
    )
    write_file(
        base / "engine" / "vendor" / "multi" / "sub_one" / "src" / "lib.rs",
        "pub fn one() -> u32 { 1 }\n",
    )
    write_file(
        base / "engine" / "vendor" / "multi" / "sub_two" / "Cargo.toml",
        '[package]\nname = "sub_two"\nversion = "0.1.0"\nedition = "2021"\n',
    )
    write_file(
        base / "engine" / "vendor" / "multi" / "sub_two" / "src" / "lib.rs",
        "pub fn two() -> u32 { 2 }\n",
    )

    write_file(
        base / "engine" / "Cargo.toml",
        '[workspace]\nresolver = "2"\nmembers = ["app"]\n'
        'exclude = ["vendor/patched_a", "vendor/patched_b", "vendor/multi/sub_one", "vendor/multi/sub_two"]\n\n'
        '[workspace.dependencies]\n'
        'shared_proj = { path = "../crates/shared_proj" }\n',
    )
    write_file(
        base / "engine" / "app" / "Cargo.toml",
        '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n\n'
        '[dependencies]\n'
        'shared_proj.workspace = true\n'
        'ext_vendor = { path = "../../vendor/ext_vendor" }\n'
        'patched_b = { path = "../vendor/patched_b" }\n'
        'sub_one = { path = "../vendor/multi/sub_one" }\n'
        'sub_two = { path = "../vendor/multi/sub_two" }\n',
    )
    write_file(
        base / "engine" / "app" / "src" / "lib.rs",
        'pub fn summary() -> String {\n'
        '    format!("{}:{}:{}:{}", shared_proj::shared_val(), ext_vendor::ext_val(), custom_b_lib::combined(), sub_one::one() + sub_two::two())\n'
        '}\n'
        '#[cfg(test)]\nmod tests {\n'
        '    #[test]\n    fn prints_summary() {\n'
        '        println!("SUMMARY={}", super::summary());\n'
        '    }\n'
        '}\n',
    )
    return base


def pack_tar(src_dir: Path, tar_path: Path) -> None:
    with tarfile.open(tar_path, "w") as tf:
        tf.add(src_dir, arcname=src_dir.name)


def unpack_tar(tar_path: Path, parent_dir: Path) -> None:
    with tarfile.open(tar_path, "r") as tf:
        tf.extractall(parent_dir, filter="data")


def bump_all_source_mtimes(repo: Path, ts: int) -> None:
    for root, dirs, files in os.walk(repo):
        dirs[:] = [d for d in dirs if d != "target" and d != ".git"]
        for f in files:
            os.utime(os.path.join(root, f), (ts, ts))


def run_cargo_test(
    ws_dir: Path, locked: bool = False, package: str | None = None
) -> tuple[str, str]:
    env = dict(os.environ)
    env["CARGO_INCREMENTAL"] = "0"
    env["CARGO_TERM_COLOR"] = "never"
    env.pop("CARGO_TARGET_DIR", None)
    cmd = ["cargo", "test", "--color=never"]
    if package:
        cmd.extend(["-p", package])
    cmd.append("--lib")
    if locked:
        cmd.append("--locked")
    cmd.extend(["--", "--nocapture"])
    res = subprocess.run(
        cmd,
        cwd=ws_dir,
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if res.returncode != 0:
        raise AssertionError(f"cargo test failed ({res.returncode}):\n{res.stdout}\n{res.stderr}")
    return res.stdout, res.stderr


def compiled_crates(stderr: str) -> set[str]:
    out = set()
    for line in stderr.splitlines():
        clean = ANSI_RE.sub("", line).strip()
        if clean.startswith("Compiling "):
            parts = clean.split()
            if len(parts) >= 2:
                out.add(parts[1])
    return out


class UnitChecks(unittest.TestCase):
    def test_compiled_crates_parses_ansi_colored_output(self):
        colored = (
            "\x1b[1m\x1b[92m   Compiling\x1b[0m bevy_pbr v0.20.1 (/repo/engine/vendor/bevy_pbr)\n"
            "\x1b[1m\x1b[92m   Compiling\x1b[0m fnv-game v0.10.1 (/repo/crates/fnv-game)\n"
            "\x1b[1m\x1b[92m    Finished\x1b[0m `release` profile in 1.2s\n"
        )
        self.assertEqual(compiled_crates(colored), {"bevy_pbr", "fnv-game"})

    def test_legacy_deps_and_fingerprint_layout_pruning_and_removal(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "target"
            rel = target / "release"
            for d in (
                rel / "build" / "patched_b-abcdef1234567890",
                rel / "build" / "app-1111111111111111",
                rel / ".fingerprint" / "patched_b-abcdef1234567890",
                rel / ".fingerprint" / "app-1111111111111111",
                rel / "deps",
            ):
                d.mkdir(parents=True, exist_ok=True)
            write_file(rel / ".fingerprint" / "patched_b-abcdef1234567890" / "lib-custom_b_lib", "fp")
            write_file(rel / "deps" / "libcustom_b_lib-abcdef1234567890.rlib", "rlib-b")
            write_file(rel / "deps" / "libapp-1111111111111111.rlib", "rlib-app")

            pkg_b = {
                "name": "patched_b",
                "targets": [{"name": "custom_b_lib", "kind": ["lib"]}],
            }
            kept, removed = rdc.clean_target_dir(target, [pkg_b])
            self.assertGreaterEqual(kept, 3)
            self.assertGreaterEqual(removed, 3)
            self.assertTrue((rel / "deps" / "libcustom_b_lib-abcdef1234567890.rlib").is_file())
            self.assertFalse((rel / "deps" / "libapp-1111111111111111.rlib").exists())

            # Removal must also remove custom `[lib] name = "custom_b_lib"` deps file.
            n_rem = rdc.remove_packages_from_target(target, [pkg_b])
            self.assertEqual(n_rem, 3)
            self.assertFalse((rel / "deps" / "libcustom_b_lib-abcdef1234567890.rlib").exists())

    def test_symlink_or_junction_rejected_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            outside = root / "outside"
            write_file(outside / "secret.rs", "pub const X: u32 = 1;\n")
            vdir = root / "vendor_pkg"
            write_file(vdir / "Cargo.toml", '[package]\nname = "v"\nversion = "0.1.0"\n')

            link_path = vdir / "linked_dir"
            created = False
            try:
                os.symlink(outside, link_path, target_is_directory=True)
                created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(link_path), str(outside)],
                        capture_output=True,
                        text=True,
                    )
                    created = res.returncode == 0
            if not created:
                self.skipTest("platform does not permit creating symlinks or junctions")

            with self.assertRaises(rdc.UnsafeVendorTreeError):
                rdc.hash_directory_tree(vdir)

            # Also verify a configured vendor ROOT that is itself a symlink/junction is rejected before canonicalization.
            repo_root = root / "repo_root"
            repo_root.mkdir()
            linked_root = repo_root / "vendor"
            root_created = False
            try:
                os.symlink(outside, linked_root, target_is_directory=True)
                root_created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(linked_root), str(outside)],
                        capture_output=True,
                        text=True,
                    )
                    root_created = res.returncode == 0
            if root_created:
                vroots = rdc.parse_vendor_roots("vendor", repo_root)
                self.assertEqual(vroots, [linked_root])
                _, hashes = rdc.compute_vendor_hashes([], repo_root, vroots)
                self.assertEqual(hashes.get("vendor"), "UNSAFE_ROOT")
                with self.assertRaises(rdc.UnsafeVendorTreeError):
                    rdc.hash_directory_tree(vroots[0])

    def test_symlink_inside_artifact_tree_rejected_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            outside = root / "outside"
            write_file(outside / "poison.rlib", "poison")
            target = root / "target"
            pkg_dir = target / "release" / "build" / "patched_a" / "abc123" / "out"
            write_file(pkg_dir / "gen.rs", "pub const X: u32 = 1;\n")
            write_file(target / "release" / "build" / "patched_a" / "abc123" / "fingerprint" / "invoked", "1")
            link_path = pkg_dir / "linked_out"
            created = False
            try:
                os.symlink(outside, link_path, target_is_directory=True)
                created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(link_path), str(outside)],
                        capture_output=True,
                        text=True,
                    )
                    created = res.returncode == 0
            if not created:
                self.skipTest("platform does not permit creating symlinks or junctions")

            pkg = {"name": "patched_a", "targets": [{"name": "patched_a", "kind": ["lib"]}]}
            with self.assertRaises(rdc.UnsafeVendorTreeError):
                rdc.collect_pkg_artifact_files(target, pkg)
            with self.assertRaises(rdc.UnsafeVendorTreeError):
                rdc.hash_pkg_artifacts(target, pkg)

    def test_unsafe_target_paths_rejected_without_deletion(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            sentinel = repo / "KEEP_ME.txt"
            write_file(sentinel, "do not delete")
            eng_sentinel = repo / "engine" / "KEEP_ENG.txt"
            write_file(eng_sentinel, "do not delete")
            crates_sentinel = repo / "crates" / "KEEP_CRATES.txt"
            write_file(crates_sentinel, "do not delete")
            gh_sentinel = repo / ".github" / "KEEP_GH.txt"
            write_file(gh_sentinel, "do not delete")
            outside = root / "outside"
            outside_sentinel = outside / "KEEP_OUT.txt"
            write_file(outside_sentinel, "do not delete")

            for bad_spec in (
                "engine -> .",
                "engine -> ..",
                "engine -> ../..",
                f"engine -> {outside}",
                ". -> .",
                ". -> ..",
                ". -> engine",
                ". -> crates",
                ". -> .github",
                "engine -> src",
                ". -> target\ntarget -> target",
            ):
                with self.subTest(spec=bad_spec):
                    with self.assertRaises(rdc.UnsafeTargetPathError):
                        rdc.main(["restore", "--repo-root", str(repo), "--workspaces", bad_spec])
                    self.assertTrue(sentinel.is_file())
                    self.assertTrue(eng_sentinel.is_file())
                    self.assertTrue(crates_sentinel.is_file())
                    self.assertTrue(gh_sentinel.is_file())
                    self.assertTrue(outside_sentinel.is_file())

            # A canonical target directory that contains Cargo.toml must also be rejected.
            bad_target_manifest = repo / "engine" / "target" / "Cargo.toml"
            write_file(bad_target_manifest, '[package]\nname = "oops"\n')
            with self.assertRaises(rdc.UnsafeTargetPathError):
                rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertTrue(bad_target_manifest.is_file())
            shutil.rmtree(repo / "engine" / "target")

            # Symlink/junction target directory pointing outside must also be rejected without deletion.
            link_target = repo / "engine" / "target"
            created = False
            try:
                os.symlink(outside, link_target, target_is_directory=True)
                created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(link_target), str(outside)],
                        capture_output=True,
                        text=True,
                    )
                    created = res.returncode == 0
            if created:
                with self.assertRaises(rdc.UnsafeTargetPathError):
                    rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
                self.assertTrue(outside_sentinel.is_file())

    def test_linked_profile_containers_and_manifest_rejected_without_mutation(self):
        def make_dir_link(dst: Path, src: Path) -> bool:
            try:
                os.symlink(src, dst, target_is_directory=True)
                return True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(dst), str(src)],
                        capture_output=True,
                        text=True,
                    )
                    return res.returncode == 0
                return False

        pkg = {"name": "app", "targets": [{"name": "app", "kind": ["lib"]}]}
        for kind in ("profile", "build", "deps", ".fingerprint"):
            with self.subTest(linked=kind), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                outside = root / "outside"
                sentinel = outside / "libapp-1111111111111111.rlib"
                write_file(sentinel, "external sentinel")
                target = root / "target"
                if kind == "profile":
                    target.mkdir()
                    link_path = target / "release"
                else:
                    (target / "release").mkdir(parents=True)
                    link_path = target / "release" / kind
                if not make_dir_link(link_path, outside):
                    self.skipTest("platform does not permit creating directory links")

                with self.assertRaises(rdc.UnsafeTargetPathError):
                    rdc.clean_target_dir(target, [])
                with self.assertRaises(rdc.UnsafeTargetPathError):
                    rdc.remove_packages_from_target(target, [pkg])
                self.assertTrue(sentinel.is_file(), f"linked {kind} allowed deleting external sentinel")

        # Linked manifest file must be rejected before read (restore) and before write (prune).
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            target.mkdir(parents=True)
            outside = root / "outside"
            ext_manifest = outside / "secret.json"
            write_file(ext_manifest, '{"version": 2, "crates": {}}\n')
            manifest_link = target / rdc.MANIFEST_NAME
            linked = False
            try:
                os.symlink(ext_manifest, manifest_link)
                linked = True
            except OSError:
                linked = False
            if linked:
                fake_info = {"external": [], "vendor": [], "project": [], "rev_deps": {}, "pkg_by_id": {}}
                with mock.patch.object(rdc, "classify_workspace", return_value=fake_info):
                    gh_restore_out = root / "restore_out.txt"
                    restore_buf = io.StringIO()
                    with (
                        mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_restore_out)}),
                        contextlib.redirect_stdout(restore_buf),
                    ):
                        rc = rdc.main(
                            ["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]
                        )
                    # cmd_restore fails open by safely discarding target/ without touching outside files.
                    self.assertEqual(rc, 0)
                    self.assertFalse(target.exists())
                    self.assertIn("::warning::", restore_buf.getvalue())
                    self.assertIn("cache-valid=false", gh_restore_out.read_text(encoding="utf-8"))
                    self.assertEqual(ext_manifest.read_text(encoding="utf-8"), '{"version": 2, "crates": {}}\n')

                    # Recreate linked manifest to verify cmd_prune rejects it without writing outside.
                    target.mkdir(parents=True)
                    os.symlink(ext_manifest, manifest_link)
                    gh_out = root / "prune_out.txt"
                    with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}):
                        rc = rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"])
                    self.assertEqual(rc, 0)
                    self.assertIn("cacheable=false", gh_out.read_text(encoding="utf-8"))
                self.assertEqual(ext_manifest.read_text(encoding="utf-8"), '{"version": 2, "crates": {}}\n')

    def test_prune_oserror_during_validation_fails_safely_with_cacheable_false(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            (repo / "engine" / "target").mkdir(parents=True)
            gh_out = root / "github_output.txt"
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(rdc, "parse_workspaces", side_effect=PermissionError("denied")),
                mock.patch.object(rdc, "clean_cargo_home") as mock_clean,
            ):
                rc = rdc.main(
                    [
                        "prune",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--clean-cargo-home",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("cacheable=false", gh_out.read_text(encoding="utf-8"))
            mock_clean.assert_not_called()

    def test_permission_error_checking_target_markers_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            target.mkdir(parents=True)
            real_lstat = os.lstat

            def denied_git_lstat(path, *args, **kwargs):
                if Path(path).name == ".git" and Path(path).parent == target.resolve():
                    raise PermissionError("access denied to target/.git")
                return real_lstat(path, *args, **kwargs)

            with mock.patch.object(os, "lstat", side_effect=denied_git_lstat):
                with self.assertRaises(PermissionError):
                    rdc.validate_workspace_target("engine", "target", repo)

                gh_out = root / "prune_denied.txt"
                with (
                    mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                    mock.patch.object(rdc, "clean_cargo_home") as mock_clean,
                ):
                    rc = rdc.main(
                        [
                            "prune",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            "engine -> target",
                            "--clean-cargo-home",
                        ]
                    )
            self.assertEqual(rc, 0)
            self.assertIn("cacheable=false", gh_out.read_text(encoding="utf-8"))
            mock_clean.assert_not_called()

    def test_second_hash_dir_linked_fingerprint_rejected_before_traversal(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            outside = root / "outside"
            write_file(outside / "secret_fp", "secret")
            target = root / "target"
            pkg_root = target / "release" / "build" / "patched_a"
            write_file(pkg_root / "aaa_hash1" / "fingerprint" / "invoked", "1")
            second_hash = pkg_root / "zzz_hash2"
            second_hash.mkdir(parents=True)
            linked_fp = second_hash / "fingerprint"
            created = False
            try:
                os.symlink(outside, linked_fp, target_is_directory=True)
                created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(linked_fp), str(outside)],
                        capture_output=True,
                        text=True,
                    )
                    created = res.returncode == 0
            if not created:
                self.skipTest("platform does not permit creating directory links")

            pkg = {"name": "patched_a", "targets": [{"name": "patched_a", "kind": ["lib"]}]}
            with self.assertRaises(rdc.UnsafeTargetPathError):
                rdc.is_cargo_1_101_pkg_dir(pkg_root)
            with self.assertRaises(rdc.UnsafeTargetPathError):
                rdc.find_pkg_fingerprint_min_mtime(target, pkg)

    def test_prune_metadata_failure_fails_safely_with_cacheable_false(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            (repo / "engine" / "target").mkdir(parents=True)
            gh_out = root / "github_output.txt"
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(
                    rdc,
                    "classify_workspace",
                    side_effect=subprocess.CalledProcessError(101, ["cargo", "metadata"]),
                ),
                mock.patch.object(rdc, "clean_cargo_home") as mock_clean,
            ):
                rc = rdc.main(
                    [
                        "prune",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--clean-cargo-home",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("cacheable=false", gh_out.read_text(encoding="utf-8"))
            mock_clean.assert_not_called()

    def test_clean_cargo_home_skipped_when_no_targets_or_flag_omitted(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            (repo / "engine").mkdir(parents=True)
            gh_out = root / "github_output.txt"

            # No target dir exists -> even with --clean-cargo-home, clean_cargo_home must NOT run.
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(rdc, "clean_cargo_home") as mock_clean,
            ):
                rc = rdc.main(
                    [
                        "prune",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--clean-cargo-home",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("cacheable=false", gh_out.read_text(encoding="utf-8"))
            mock_clean.assert_not_called()

            # Target exists, prune succeeds, but --clean-cargo-home omitted -> clean_cargo_home must NOT run.
            (repo / "engine" / "target").mkdir(parents=True)
            fake_info = {
                "external": [{"name": "serde", "version": "1.0.0", "targets": []}],
                "vendor": [],
                "project": [],
                "rev_deps": {},
                "pkg_by_id": {},
            }
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "clean_cargo_home") as mock_clean,
            ):
                rc = rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            mock_clean.assert_not_called()

    def test_restore_fault_tolerance_discards_target_and_continues(self):
        for label, exc in (
            ("missing-cargo", FileNotFoundError("cargo not found")),
            ("unreadable-file", PermissionError("access denied")),
            ("corrupt-metadata", subprocess.CalledProcessError(101, ["cargo", "metadata"])),
        ):
            with self.subTest(case=label), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                repo = root / "repo"
                target = repo / "engine" / "target"
                write_file(target / "release" / "deps" / "stale.rlib", "stale bytes")
                gh_out = root / "github_output.txt"
                buf = io.StringIO()
                with (
                    mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                    mock.patch.object(rdc, "classify_workspace", side_effect=exc),
                    contextlib.redirect_stdout(buf),
                ):
                    rc = rdc.main(
                        [
                            "restore",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            "engine -> target",
                            "--cache-hit",
                            "true",
                        ]
                    )
                self.assertEqual(rc, 0)
                self.assertFalse(target.exists(), f"{label}: stale target must be removed")
                out = buf.getvalue()
                self.assertIn("::warning::", out)
                self.assertIn("CACHE_FORMAT_VERSION", out)
                self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))

    def test_restore_discards_target_with_linked_profile_without_deleting_outside(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            target.mkdir(parents=True)
            outside = root / "outside"
            sentinel = outside / "precious.txt"
            write_file(sentinel, "must survive")
            linked_profile = target / "release"
            created = False
            try:
                os.symlink(outside, linked_profile, target_is_directory=True)
                created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(linked_profile), str(outside)],
                        capture_output=True,
                        text=True,
                    )
                    created = res.returncode == 0
            if not created:
                self.skipTest("platform does not permit creating directory links")

            fake_info = {
                "external": [],
                "vendor": [
                    {
                        "id": "v1",
                        "name": "patched_a",
                        "targets": [{"name": "patched_a", "kind": ["lib"]}],
                        "_vendor_dir": repo / "vendor" / "patched_a",
                        "_vendor_rel": "vendor/patched_a",
                    }
                ],
                "project": [],
                "rev_deps": {},
                "pkg_by_id": {"v1": {"id": "v1", "name": "patched_a", "targets": []}},
            }
            gh_out = root / "github_output.txt"
            buf = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                contextlib.redirect_stdout(buf),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            self.assertFalse(target.exists())
            self.assertTrue(sentinel.is_file(), "rmtree_no_follow must never delete outside link targets")
            self.assertEqual(sentinel.read_text(encoding="utf-8"), "must survive")
            self.assertIn("::warning::", buf.getvalue())
            self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))

    def test_restore_stops_nonzero_only_when_target_removal_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            write_file(target / "release" / "deps" / "stale.rlib", "stale bytes")
            gh_out = root / "github_output.txt"
            buf = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(rdc, "classify_workspace", side_effect=PermissionError("read failed")),
                mock.patch.object(rdc, "rmtree_no_follow", side_effect=PermissionError("unlink failed")),
                contextlib.redirect_stdout(buf),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 1)
            self.assertIn("::error::", buf.getvalue())
            self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))

    def test_restore_mtime_failure_discards_target_or_stops_on_removal_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            vdir = repo / "vendor" / "patched_a"
            write_file(vdir / "Cargo.toml", '[package]\nname = "patched_a"\nversion = "0.1.0"\n')
            target = repo / "engine" / "target"
            pkg = {
                "id": "v1",
                "name": "patched_a",
                "targets": [{"name": "patched_a", "kind": ["lib"]}],
                "manifest_path": str(vdir / "Cargo.toml"),
                "_vendor_dir": vdir,
                "_vendor_rel": "vendor/patched_a",
            }
            write_file(target / "release" / "deps" / "libpatched_a-1111111111111111.rlib", "rlib")
            write_file(
                target / "release" / ".fingerprint" / "patched_a-1111111111111111" / "invoked.timestamp",
                "ts",
            )
            art_sha = rdc.hash_pkg_artifacts(target, pkg)
            src_sha = rdc.hash_directory_tree(vdir)
            write_file(
                target / rdc.MANIFEST_NAME,
                json.dumps(
                    {
                        "version": rdc.MANIFEST_VERSION,
                        "cache_workspace_libs": False,
                        "crates": {
                            "patched_a": {
                                "kind": "vendor",
                                "rel_dir": "vendor/patched_a",
                                "sha256": src_sha,
                                "artifacts_sha256": art_sha,
                                "mtime_sec": 1_700_000_000,
                            }
                        },
                        "unbuilt": [],
                        "uncacheable": [],
                    }
                ),
            )
            fake_info = {
                "external": [],
                "vendor": [pkg],
                "project": [],
                "rev_deps": {},
                "pkg_by_id": {"v1": pkg},
            }

            # Case 1: set_dir_mtime fails -> target discarded safely, exit 0.
            gh_out = root / "out1.txt"
            buf = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "set_dir_mtime", side_effect=PermissionError("utime denied")),
                contextlib.redirect_stdout(buf),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            self.assertFalse(target.exists())
            self.assertIn("timestamp normalization failed", buf.getvalue())
            self.assertIn("::warning::", buf.getvalue())
            self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))

            # Case 2: set_dir_mtime fails AND target removal also fails -> exit 1.
            write_file(target / "release" / "deps" / "libpatched_a-1111111111111111.rlib", "rlib")
            write_file(
                target / "release" / ".fingerprint" / "patched_a-1111111111111111" / "invoked.timestamp",
                "ts",
            )
            art_sha = rdc.hash_pkg_artifacts(target, pkg)
            write_file(
                target / rdc.MANIFEST_NAME,
                json.dumps(
                    {
                        "version": rdc.MANIFEST_VERSION,
                        "cache_workspace_libs": False,
                        "crates": {
                            "patched_a": {
                                "kind": "vendor",
                                "rel_dir": "vendor/patched_a",
                                "sha256": src_sha,
                                "artifacts_sha256": art_sha,
                                "mtime_sec": 1_700_000_000,
                            }
                        },
                        "unbuilt": [],
                        "uncacheable": [],
                    }
                ),
            )
            gh_out2 = root / "out2.txt"
            buf2 = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out2)}),
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "set_dir_mtime", side_effect=PermissionError("utime denied")),
                mock.patch.object(rdc, "rmtree_no_follow", side_effect=PermissionError("rm denied")),
                contextlib.redirect_stdout(buf2),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 1)
            self.assertIn("timestamp normalization failed", buf2.getvalue())
            self.assertIn("::error::", buf2.getvalue())
            self.assertIn("cache-valid=false", gh_out2.read_text(encoding="utf-8"))

            # Case 3: file os.utime succeeds, but directory os.utime inside set_dir_mtime fails ->
            # exception propagates to cmd_restore recovery, discards target, emits ::warning::, exit 0.
            write_file(target / "release" / "deps" / "libpatched_a-1111111111111111.rlib", "rlib")
            write_file(
                target / "release" / ".fingerprint" / "patched_a-1111111111111111" / "invoked.timestamp",
                "ts",
            )
            art_sha = rdc.hash_pkg_artifacts(target, pkg)
            write_file(
                target / rdc.MANIFEST_NAME,
                json.dumps(
                    {
                        "version": rdc.MANIFEST_VERSION,
                        "cache_workspace_libs": False,
                        "crates": {
                            "patched_a": {
                                "kind": "vendor",
                                "rel_dir": "vendor/patched_a",
                                "sha256": src_sha,
                                "artifacts_sha256": art_sha,
                                "mtime_sec": 1_700_000_000,
                            }
                        },
                        "unbuilt": [],
                        "uncacheable": [],
                    }
                ),
            )
            real_utime = os.utime
            touched_files: list[Path] = []

            def fail_dir_utime_only(path, *args, **kwargs):
                p = Path(path)
                if p.is_dir():
                    raise PermissionError(f"dir utime denied: {p}")
                touched_files.append(p)
                return real_utime(path, *args, **kwargs)

            gh_out3 = root / "out3.txt"
            buf3 = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out3)}),
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(os, "utime", side_effect=fail_dir_utime_only),
                contextlib.redirect_stdout(buf3),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            self.assertTrue(touched_files, "file os.utime should have run before directory os.utime failed")
            self.assertFalse(target.exists(), "directory os.utime failure must discard restored target")
            self.assertIn("timestamp normalization failed", buf3.getvalue())
            self.assertIn("dir utime denied", buf3.getvalue())
            self.assertIn("::warning::", buf3.getvalue())
            self.assertIn("cache-valid=false", gh_out3.read_text(encoding="utf-8"))

    def test_restore_exact_cache_hit_warning_only_when_exact_hit_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            write_file(target / rdc.MANIFEST_NAME, "not valid json")
            fake_info = {"external": [], "vendor": [], "project": [], "rev_deps": {}, "pkg_by_id": {}}

            # Exact hit rejected -> emits ::warning:: pointing to CACHE_FORMAT_VERSION.
            buf_hit = io.StringIO()
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                contextlib.redirect_stdout(buf_hit),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "true",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertFalse(target.exists(), "corrupt manifest must trigger full target discard")
            self.assertIn("::warning::", buf_hit.getvalue())
            self.assertIn("CACHE_FORMAT_VERSION", buf_hit.getvalue())

            # Fallback/miss rejected -> discards target with warning, does NOT emit exact-hit warning.
            write_file(target / rdc.MANIFEST_NAME, "not valid json")
            buf_miss = io.StringIO()
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                contextlib.redirect_stdout(buf_miss),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "false",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertFalse(target.exists())
            self.assertNotIn("Exact Actions cache hit failed validation", buf_miss.getvalue())

            # Cold exact hit (target missing) -> still emits exact-hit ::warning:: and cache-valid=false.
            gh_cold = root / "cold_out.txt"
            buf_cold = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_cold)}),
                contextlib.redirect_stdout(buf_cold),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "true",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("Exact Actions cache hit failed validation", buf_cold.getvalue())
            self.assertIn("cache-valid=false", gh_cold.read_text(encoding="utf-8"))

            # Fatal cleanup failure on exact hit -> emits BOTH ::error:: and exact-hit ::warning::.
            write_file(target / rdc.MANIFEST_NAME, "not valid json")
            gh_fatal = root / "fatal_out.txt"
            buf_fatal = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_fatal)}),
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "rmtree_no_follow", side_effect=PermissionError("rm denied")),
                contextlib.redirect_stdout(buf_fatal),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "true",
                    ]
                )
            self.assertEqual(rc, 1)
            self.assertIn("::error::", buf_fatal.getvalue())
            self.assertIn("Exact Actions cache hit failed validation", buf_fatal.getvalue())
            self.assertIn("cache-valid=false", gh_fatal.read_text(encoding="utf-8"))

    def test_restore_unreadable_manifest_and_unexpected_exceptions_discard_target(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            write_file(target / rdc.MANIFEST_NAME, '{"version": 2, "crates": {}}')
            write_file(target / "release" / "deps" / "keep.rlib", "rlib")
            fake_info = {"external": [], "vendor": [], "project": [], "rev_deps": {}, "pkg_by_id": {}}

            # Unreadable manifest (PermissionError reading file) -> full discard + ::warning:: + exit 0.
            real_read_text = Path.read_text

            def denied_manifest_read(self_path: Path, *args, **kwargs):
                if self_path.name == rdc.MANIFEST_NAME:
                    raise PermissionError("manifest unreadable")
                return real_read_text(self_path, *args, **kwargs)

            gh_out = root / "out_unreadable.txt"
            buf = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(Path, "read_text", denied_manifest_read),
                contextlib.redirect_stdout(buf),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            self.assertFalse(target.exists())
            self.assertIn("::warning::", buf.getvalue())
            self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))

            # Unexpected AttributeError / RuntimeError inside cache processing -> full discard + exit 0.
            for exc in (AttributeError("malformed metadata"), RuntimeError("unexpected path error")):
                write_file(target / "release" / "deps" / "stale.rlib", "stale")
                gh_err = root / f"out_{type(exc).__name__}.txt"
                buf_err = io.StringIO()
                with (
                    mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_err)}),
                    mock.patch.object(rdc, "classify_workspace", side_effect=exc),
                    contextlib.redirect_stdout(buf_err),
                ):
                    rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
                self.assertEqual(rc, 0)
                self.assertFalse(target.exists())
                self.assertIn("::warning::", buf_err.getvalue())
                self.assertIn("cache-valid=false", gh_err.read_text(encoding="utf-8"))

    def test_restore_vendor_root_failure_discards_targets_or_stops_on_removal_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            write_file(target / "release" / "deps" / "stale.rlib", "stale")
            gh_out = root / "vroot_out.txt"
            buf = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                mock.patch.object(
                    rdc,
                    "parse_vendor_roots",
                    side_effect=rdc.UnsafeVendorTreeError("vendor root unreadable"),
                ),
                contextlib.redirect_stdout(buf),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "true",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertFalse(target.exists())
            self.assertIn("::warning::", buf.getvalue())
            self.assertIn("Exact Actions cache hit failed validation", buf.getvalue())
            self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))

            # Removal failure during vendor-root recovery -> stops with exit 1 + ::error::.
            write_file(target / "release" / "deps" / "stale.rlib", "stale")
            gh_fail = root / "vroot_fail.txt"
            buf_fail = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_fail)}),
                mock.patch.object(rdc, "parse_vendor_roots", side_effect=PermissionError("denied")),
                mock.patch.object(rdc, "rmtree_no_follow", side_effect=PermissionError("rm denied")),
                contextlib.redirect_stdout(buf_fail),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 1)
            self.assertIn("::error::", buf_fail.getvalue())
            self.assertIn("cache-valid=false", gh_fail.read_text(encoding="utf-8"))

    def test_restore_multi_workspace_partial_recovery_and_witness_utime_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            vdir = repo / "vendor" / "patched_a"
            write_file(vdir / "Cargo.toml", '[package]\nname = "patched_a"\nversion = "0.1.0"\n')
            witness = vdir / "src" / "lib.rs"
            write_file(witness, "pub fn x() -> u32 { 1 }\n")

            root_target = repo / "target"
            eng_target = repo / "engine" / "target"
            pkg = {
                "id": "v1",
                "name": "patched_a",
                "targets": [{"name": "patched_a", "kind": ["lib"]}],
                "manifest_path": str(vdir / "Cargo.toml"),
                "_vendor_dir": vdir,
                "_vendor_rel": "vendor/patched_a",
            }
            src_sha = rdc.hash_directory_tree(vdir)

            def populate_valid_target(tgt: Path) -> None:
                write_file(tgt / "release" / "deps" / "libpatched_a-1111111111111111.rlib", "rlib")
                write_file(
                    tgt / "release" / ".fingerprint" / "patched_a-1111111111111111" / "invoked.timestamp",
                    "ts",
                )
                art_sha = rdc.hash_pkg_artifacts(tgt, pkg)
                write_file(
                    tgt / rdc.MANIFEST_NAME,
                    json.dumps(
                        {
                            "version": rdc.MANIFEST_VERSION,
                            "cache_workspace_libs": False,
                            "crates": {
                                "patched_a": {
                                    "kind": "vendor",
                                    "rel_dir": "vendor/patched_a",
                                    "sha256": src_sha,
                                    "artifacts_sha256": art_sha,
                                    "mtime_sec": 1_700_000_000,
                                    "precalc_witness": {
                                        "rel": "src/lib.rs",
                                        "mtime_ns": 1_700_000_000_000_000_000,
                                    },
                                }
                            },
                            "unbuilt": [],
                            "uncacheable": [],
                        }
                    ),
                )

            # Case 1: workspace 1 valid, workspace 2 fails -> workspace 2 discarded, workspace 1 preserved.
            populate_valid_target(root_target)
            write_file(eng_target / "release" / "deps" / "stale.rlib", "stale")
            valid_info = {
                "external": [],
                "vendor": [pkg],
                "project": [],
                "rev_deps": {},
                "pkg_by_id": {"v1": pkg},
            }

            def classify_ws(ws_root: Path, *_args, **_kwargs):
                if ws_root.resolve() == (repo / "engine").resolve():
                    raise PermissionError("engine metadata denied")
                return valid_info

            gh_out1 = root / "multi1.txt"
            buf1 = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out1)}),
                mock.patch.object(rdc, "classify_workspace", side_effect=classify_ws),
                contextlib.redirect_stdout(buf1),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        ". -> target\nengine -> target",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertTrue(root_target.is_dir(), "valid workspace 1 target should remain")
            self.assertFalse(eng_target.exists(), "faulted workspace 2 target must be discarded")
            self.assertIn("::warning::", buf1.getvalue())
            self.assertIn("cache-valid=false", gh_out1.read_text(encoding="utf-8"))

            # Case 2: both workspaces valid, witness os.utime fails -> BOTH targets discarded, exit 0.
            populate_valid_target(root_target)
            populate_valid_target(eng_target)
            real_utime = os.utime

            def fail_witness_utime(path, *args, **kwargs):
                if Path(path).resolve() == witness.resolve() and "ns" in kwargs:
                    raise RuntimeError("witness utime failed")
                return real_utime(path, *args, **kwargs)

            gh_out2 = root / "multi2.txt"
            buf2 = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out2)}),
                mock.patch.object(rdc, "classify_workspace", return_value=valid_info),
                mock.patch.object(os, "utime", side_effect=fail_witness_utime),
                contextlib.redirect_stdout(buf2),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        ". -> target\nengine -> target",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertFalse(root_target.exists(), "witness failure must discard root target")
            self.assertFalse(eng_target.exists(), "witness failure must discard engine target")
            self.assertIn("::warning::", buf2.getvalue())
            self.assertIn("cache-valid=false", gh_out2.read_text(encoding="utf-8"))

    @unittest.skipUnless(os.name == "nt", "Windows NTFS junction and handle-lock test")
    def test_rmtree_no_follow_windows_junction_and_handle_lock_block_substitution(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            outside = root / "outside"
            sentinel = outside / "keep.txt"
            write_file(sentinel, "junction sentinel")
            target = root / "target"
            sub = target / "sub"
            ro_file = sub / "ro.txt"
            write_file(ro_file, "readonly data")
            os.chmod(ro_file, 0o444)
            os.chmod(sub, 0o555)
            junction = target / "junc_dir"
            res = subprocess.run(
                ["cmd", "/c", "mklink", "/J", str(junction), str(outside)],
                capture_output=True,
                text=True,
            )
            if res.returncode != 0:
                self.skipTest("mklink /J unavailable on host")

            # Attempt to rename/substitute `sub` while `_rmtree_no_follow_win` holds its handle open;
            # Windows MUST reject the rename because the handle omits FILE_SHARE_DELETE.
            real_scandir = os.scandir
            rename_blocked: list[bool] = []

            def scandir_attempting_rename(p, *args, **kwargs):
                if Path(str(p).removeprefix("\\\\?\\")).resolve() == sub.resolve():
                    try:
                        os.rename(sub, root / "substituted")
                        rename_blocked.append(False)
                    except PermissionError:
                        rename_blocked.append(True)
                return real_scandir(p, *args, **kwargs)

            with mock.patch.object(os, "scandir", side_effect=scandir_attempting_rename):
                rdc.rmtree_no_follow(target)

            self.assertEqual(rename_blocked, [True], "open directory handle must block concurrent rename")
            self.assertFalse(target.exists())
            self.assertTrue(sentinel.is_file())
            self.assertEqual(sentinel.read_text(encoding="utf-8"), "junction sentinel")

    def test_rmtree_no_follow_posix_dispatch_and_fd_substitution_defense(self):
        # 1. Production dispatcher on CPython 3.11 POSIX (where os.lstat is NOT in os.supports_dir_fd,
        #    only os.stat is) MUST select _rmtree_no_follow_fd, and fail closed if unsupported.
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "target"
            target.mkdir()
            cpython311_dir_fd = {os.open, os.stat, os.unlink, os.rmdir}
            with (
                mock.patch.object(rdc.os, "name", "posix"),
                mock.patch.object(rdc.os, "O_NOFOLLOW", 0x20000, create=True),
                mock.patch.object(rdc.os, "supports_dir_fd", cpython311_dir_fd),
                mock.patch.object(rdc.os, "supports_follow_symlinks", {os.stat}),
                mock.patch.object(rdc.os, "supports_fd", {os.listdir}),
                mock.patch.object(rdc, "_rmtree_no_follow_fd") as mock_fd,
                mock.patch.object(rdc, "_rmtree_no_follow_win") as mock_win,
            ):
                self.assertTrue(rdc._supports_fd_rmtree())
                rdc.rmtree_no_follow(target)
                mock_fd.assert_called_once_with(target)
                mock_win.assert_not_called()

            # Unsupported POSIX host without dir_fd must fail closed rather than falling back unsafely.
            with (
                mock.patch.object(rdc.os, "name", "posix"),
                mock.patch.object(rdc.os, "supports_dir_fd", set()),
            ):
                self.assertFalse(rdc._supports_fd_rmtree())
                with self.assertRaises(rdc.UnsafeTargetPathError):
                    rdc.rmtree_no_follow(target)

        # 2. On real POSIX hosts (e.g. Ubuntu CI), verify production _supports_fd_rmtree() is True
        #    and removes a nested symlink without touching outside files.
        if os.name != "nt":
            self.assertTrue(rdc._supports_fd_rmtree())
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                outside = root / "outside"
                sentinel = outside / "keep.txt"
                write_file(sentinel, "posix sentinel")
                target = root / "target"
                target.mkdir()
                os.symlink(outside, target / "linked_dir")
                rdc.rmtree_no_follow(target)
                self.assertFalse(target.exists())
                self.assertTrue(sentinel.is_file())
                self.assertEqual(sentinel.read_text(encoding="utf-8"), "posix sentinel")

        # 3. Descriptor-relative _rmtree_entry_fd rejects root symlinks, unlinks child symlinks
        #    without opening them, and detects inode substitution between stat and fstat(child_fd).
        def make_stat(mode: int, ino: int) -> os.stat_result:
            return os.stat_result((mode, ino, 1, 1, 0, 0, 0, 0, 0, 0))

        # Root symlink -> UnsafeTargetPathError without unlink/open.
        with (
            mock.patch.object(os, "stat", return_value=make_stat(stat.S_IFLNK | 0o777, 10)),
            mock.patch.object(os, "unlink") as mock_unlink,
            mock.patch.object(os, "open") as mock_open,
        ):
            with self.assertRaises(rdc.UnsafeTargetPathError):
                rdc._rmtree_entry_fd(99, "target", is_root=True)
            mock_unlink.assert_not_called()
            mock_open.assert_not_called()

        # Child symlink -> unlinked via dir_fd without calling open.
        with (
            mock.patch.object(os, "stat", return_value=make_stat(stat.S_IFLNK | 0o777, 11)),
            mock.patch.object(os, "unlink") as mock_unlink,
            mock.patch.object(os, "open") as mock_open,
        ):
            rdc._rmtree_entry_fd(99, "linked_sub", is_root=False)
            mock_unlink.assert_called_once_with("linked_sub", dir_fd=99)
            mock_open.assert_not_called()

        # Inode substitution between stat(dir_fd) and fstat(child_fd) -> UnsafeTargetPathError before listdir.
        with (
            mock.patch.object(rdc.os, "O_NOFOLLOW", 0x20000, create=True),
            mock.patch.object(os, "stat", return_value=make_stat(stat.S_IFDIR | 0o755, 100)),
            mock.patch.object(os, "open", return_value=123),
            mock.patch.object(os, "fstat", return_value=make_stat(stat.S_IFDIR | 0o755, 200)),
            mock.patch.object(os, "listdir") as mock_listdir,
            mock.patch.object(os, "close") as mock_close,
        ):
            with self.assertRaises(rdc.UnsafeTargetPathError):
                rdc._rmtree_entry_fd(99, "sub", is_root=False)
            mock_listdir.assert_not_called()
            mock_close.assert_called_once_with(123)

    def test_restore_phase2_probe_error_finalizes_cleanly_with_error_and_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            write_file(target / "release" / "deps" / "stale.rlib", "stale")
            real_exists = rdc._path_exists_or_link

            # Case 1: Phase 1 succeeds (2 target checks: parse_workspaces + Phase 1 assert);
            # Phase 2 target probe (3rd check onward) raises PermissionError -> finalized exit 1.
            calls = {"target_checks": 0}

            def fail_phase2_probe(p: Path) -> bool:
                if p.resolve(strict=False) == target.resolve(strict=False):
                    calls["target_checks"] += 1
                    if calls["target_checks"] >= 3:
                        raise PermissionError("phase2 probe denied")
                return real_exists(p)

            gh_out1 = root / "p2_out1.txt"
            buf1 = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out1)}),
                mock.patch.object(rdc, "_path_exists_or_link", side_effect=fail_phase2_probe),
                contextlib.redirect_stdout(buf1),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "true",
                    ]
                )
            self.assertEqual(rc, 1)
            self.assertIn("::error::", buf1.getvalue())
            self.assertIn("Exact Actions cache hit failed validation", buf1.getvalue())
            self.assertIn("cache-valid=false", gh_out1.read_text(encoding="utf-8"))

            # Case 2: _discard_all_targets existence probe raises PermissionError -> finalized exit 1.
            calls["target_checks"] = 0
            gh_out2 = root / "p2_out2.txt"
            buf2 = io.StringIO()
            with (
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out2)}),
                mock.patch.object(rdc, "parse_vendor_roots", side_effect=ValueError("bad roots")),
                mock.patch.object(rdc, "_path_exists_or_link", side_effect=fail_phase2_probe),
                contextlib.redirect_stdout(buf2),
            ):
                rc = rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-hit",
                        "true",
                    ]
                )
            self.assertEqual(rc, 1)
            self.assertIn("::error::", buf2.getvalue())
            self.assertIn("Exact Actions cache hit failed validation", buf2.getvalue())
            self.assertIn("cache-valid=false", gh_out2.read_text(encoding="utf-8"))


class RealRepoOfflineKeys(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo"), "needs cargo")
    def test_real_repo_offline_keys_and_vendor_discovery(self):
        # Strictly offline: uses `cargo metadata --no-deps` + on-disk vendor hashing only.
        ws = rdc.parse_workspaces("engine -> target", ROOT)
        vroots = rdc.parse_vendor_roots("vendor,engine/vendor", ROOT)
        dep_hash = rdc.compute_dep_hash(ws, ROOT)
        vendor_hash, dir_hashes = rdc.compute_vendor_hashes(ws, ROOT, vroots)

        self.assertEqual(len(dep_hash), 12)
        self.assertEqual(len(vendor_hash), 12)
        for expected_dir in (
            "vendor/rapier3d",
            "engine/vendor/bevy_pbr",
            "engine/vendor/bevy_render",
            "engine/vendor/naga",
            "engine/vendor/wgpu-hal",
            "engine/vendor/gilrs",
            "engine/vendor/opus-rs",
            "engine/vendor/wgpu-ffx",
        ):
            self.assertIn(expected_dir, dir_hashes, f"{expected_dir} should be hashed offline")
            self.assertEqual(len(dir_hashes[expected_dir]), 64)


@unittest.skipUnless(shutil.which("cargo"), "needs cargo")
class EndToEndCargoCache(unittest.TestCase):
    def test_content_validated_vendor_cache_lifecycle(self):
        # Simulate ci.yml's workflow-level CARGO_TERM_COLOR=always to prove tests stay green in CI.
        prev_color = os.environ.get("CARGO_TERM_COLOR")
        os.environ["CARGO_TERM_COLOR"] = "always"
        try:
            with tempfile.TemporaryDirectory() as tmp:
                tmp_path = Path(tmp)
                repo = make_fixture_repo(tmp_path / "repo")
                engine_dir = repo / "engine"
                target_dir = engine_dir / "target"
                archive = tmp_path / "cache.tar"

                # 1. Cold build + prune + pack cache
                out1, err1 = run_cargo_test(engine_dir)
                self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:3", out1)
                self.assertTrue(
                    {"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two", "shared_proj", "app"}.issubset(
                        compiled_crates(err1)
                    )
                )

                ws = rdc.parse_workspaces("engine -> target", repo)
                vroots = rdc.parse_vendor_roots("vendor,engine/vendor", repo)
                dep_h1 = rdc.compute_dep_hash(ws, repo)
                ven_h1, _ = rdc.compute_vendor_hashes(ws, repo, vroots)

                rc = rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"])
                self.assertEqual(rc, 0)

                manifest = json.loads((target_dir / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
                self.assertEqual(
                    set(manifest["crates"].keys()),
                    {"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two"},
                )
                for entry in manifest["crates"].values():
                    self.assertIn("artifacts_sha256", entry)
                    self.assertEqual(len(entry["artifacts_sha256"]), 64)

                for prof in rdc.iter_profile_dirs(target_dir):
                    bdir = prof / "build"
                    if bdir.is_dir():
                        names = {p.name for p in bdir.iterdir()}
                        self.assertNotIn("app", names)
                        self.assertNotIn("shared_proj", names)

                pack_tar(target_dir, archive)

                # 2. Exact hit after simulated fresh checkout (+120s mtime)
                shutil.rmtree(target_dir)
                bump_all_source_mtimes(repo, int(time.time()) + 120)
                unpack_tar(archive, engine_dir)
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
                out2, err2 = run_cargo_test(engine_dir, locked=True)
                self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:3", out2)
                rebuilt2 = compiled_crates(err2)
                self.assertTrue(
                    rebuilt2.isdisjoint({"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two"}),
                    f"unexpected vendor rebuild: {rebuilt2}",
                )
                self.assertTrue({"shared_proj", "app"}.issubset(rebuilt2))

                # 3. Backdated vendor .rs edit (2020-01-01) -> rebuilds patched_a + renamed-lib patched_b; ext_vendor stays cached
                patched_a_rs = repo / "engine" / "vendor" / "patched_a" / "src" / "lib.rs"
                write_file(
                    patched_a_rs,
                    'include!(concat!(env!("OUT_DIR"), "/gen.rs"));\n'
                    'pub fn code_ver() -> &\'static str { "RS_V2" }\n',
                )
                os.utime(patched_a_rs, (1577836800, 1577836800))

                self.assertEqual(dep_h1, rdc.compute_dep_hash(ws, repo))
                self.assertNotEqual(ven_h1, rdc.compute_vendor_hashes(ws, repo, vroots)[0])

                shutil.rmtree(target_dir)
                unpack_tar(archive, engine_dir)
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
                out3, err3 = run_cargo_test(engine_dir, locked=True)
                self.assertIn("SUMMARY=7:11:RS_V2:ALPHA_V1:EXTRA_PRESENT:3", out3)
                rebuilt3 = compiled_crates(err3)
                self.assertTrue({"patched_a", "patched_b"}.issubset(rebuilt3))
                self.assertNotIn("ext_vendor", rebuilt3)

                # 4. Backdated build.rs data edit + file deletion inside vendor crate
                write_file(
                    patched_a_rs,
                    'include!(concat!(env!("OUT_DIR"), "/gen.rs"));\n'
                    'pub fn code_ver() -> &\'static str { "RS_V1" }\n',
                )
                data_txt = repo / "engine" / "vendor" / "patched_a" / "data" / "table.txt"
                write_file(data_txt, "ALPHA_V2")
                os.utime(data_txt, (1577836800, 1577836800))
                (repo / "engine" / "vendor" / "patched_a" / "data" / "extra.txt").unlink()

                shutil.rmtree(target_dir)
                unpack_tar(archive, engine_dir)
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
                out4, err4 = run_cargo_test(engine_dir, locked=True)
                self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V2:MISSING:3", out4)
                self.assertTrue({"patched_a", "patched_b"}.issubset(compiled_crates(err4)))

                # 5. Corrupt manifest -> conservative invalidation of all vendor crates
                write_file(data_txt, "ALPHA_V1")
                write_file(repo / "engine" / "vendor" / "patched_a" / "data" / "extra.txt", "EXTRA_PRESENT")
                shutil.rmtree(target_dir)
                unpack_tar(archive, engine_dir)
                (target_dir / rdc.MANIFEST_NAME).write_text("{corrupt json", encoding="utf-8")
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
                out5, err5 = run_cargo_test(engine_dir, locked=True)
                self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:3", out5)
                self.assertTrue({"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two"}.issubset(compiled_crates(err5)))

                # 6. Shared multi-crate vendor dir (`multi/sub_one` + `sub_two`): removing one sibling's
                #    artifacts (layout-agnostic) must invalidate the entire shared vendor dir.
                shutil.rmtree(target_dir)
                unpack_tar(archive, engine_dir)
                sub_two_pkg = {"name": "sub_two", "targets": [{"name": "sub_two", "kind": ["lib"]}]}
                removed_sub = rdc.remove_packages_from_target(target_dir, [sub_two_pkg])
                self.assertGreater(removed_sub, 0, "expected sub_two artifacts to be removed")
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
                _, err6 = run_cargo_test(engine_dir, locked=True)
                self.assertTrue({"sub_one", "sub_two"}.issubset(compiled_crates(err6)))

                # 7. Virtual engine/Cargo.toml edit rotates Level-2 dep_hash
                eng_toml = repo / "engine" / "Cargo.toml"
                eng_toml.write_text(
                    eng_toml.read_text(encoding="utf-8") + "\n[profile.release]\nopt-level = 2\n",
                    encoding="utf-8",
                )
                self.assertNotEqual(dep_h1, rdc.compute_dep_hash(ws, repo))
        finally:
            if prev_color is None:
                os.environ.pop("CARGO_TERM_COLOR", None)
            else:
                os.environ["CARGO_TERM_COLOR"] = prev_color

    def test_swapped_artifact_detected_even_with_matching_manifest_and_timestamps(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")
            engine_dir = repo / "engine"
            target_dir = engine_dir / "target"

            # Build V1 and save its target dir
            run_cargo_test(engine_dir)
            self.assertEqual(rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            v1_archive = tmp_path / "v1.tar"
            pack_tar(target_dir, v1_archive)

            # Build V2 with modified patched_a OUT_DIR output (`ALPHA_POISON`)
            data_txt = repo / "engine" / "vendor" / "patched_a" / "data" / "table.txt"
            write_file(data_txt, "ALPHA_POISON")
            run_cargo_test(engine_dir)
            # Capture the V2 generated `gen.rs` bytes, then restore source back to V1
            v2_gen_files = list(target_dir.rglob("gen.rs"))
            self.assertTrue(v2_gen_files)
            v2_gen_bytes = v2_gen_files[0].read_bytes()
            write_file(data_txt, "ALPHA_V1")

            # Unpack V1 archive (with V1 manifest & timestamps!), but swap V2's gen.rs into V1's target
            shutil.rmtree(target_dir)
            unpack_tar(v1_archive, engine_dir)
            for gen_f in target_dir.rglob("gen.rs"):
                st = gen_f.stat()
                gen_f.write_bytes(v2_gen_bytes)
                os.utime(gen_f, (st.st_atime, st.st_mtime))

            # restore MUST catch the swapped artifact via `artifacts_sha256` and force rebuild!
            self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            out, err = run_cargo_test(engine_dir, locked=True)
            self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:3", out)
            self.assertTrue({"patched_a", "patched_b"}.issubset(compiled_crates(err)))

    def test_stale_cargo_lock_not_mutated_by_restore(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")
            engine_dir = repo / "engine"
            target_dir = engine_dir / "target"

            # Initial build generates a valid engine/Cargo.lock
            run_cargo_test(engine_dir)
            self.assertEqual(rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            lock_path = engine_dir / "Cargo.lock"
            original_lock_bytes = lock_path.read_bytes()

            # Make Cargo.lock stale by changing app's version in Cargo.toml without updating Cargo.lock
            app_toml = engine_dir / "app" / "Cargo.toml"
            app_toml.write_text(app_toml.read_text(encoding="utf-8").replace('version = "0.1.0"', 'version = "0.2.0"'), encoding="utf-8")

            # restore MUST NOT mutate Cargo.lock and MUST discard target cleanly
            rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            self.assertEqual(lock_path.read_bytes(), original_lock_bytes, "restore mutated stale Cargo.lock!")
            self.assertFalse(target_dir.exists(), "stale-lock restore should discard cached target")

            # Subsequent --locked build MUST fail cleanly
            with self.assertRaises(AssertionError):
                run_cargo_test(engine_dir, locked=True)

    def test_deleted_cargo_lock_not_recreated_by_restore(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")
            engine_dir = repo / "engine"
            target_dir = engine_dir / "target"

            # Initial build generates a valid engine/Cargo.lock and pruned target cache
            run_cargo_test(engine_dir)
            self.assertEqual(rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            lock_path = engine_dir / "Cargo.lock"
            self.assertTrue(lock_path.is_file())

            # Delete Cargo.lock (simulating a PR that removes a tracked lockfile)
            lock_path.unlink()
            self.assertFalse(lock_path.exists())

            # restore MUST pass --locked unconditionally, NOT recreate Cargo.lock, and discard target
            rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"])
            self.assertEqual(rc, 0)
            self.assertFalse(lock_path.exists(), "restore recreated deleted Cargo.lock!")
            self.assertFalse(target_dir.exists(), "deleted-lock restore should discard cached target")

            # Subsequent --locked build MUST reject the missing lockfile
            with self.assertRaises(AssertionError):
                run_cargo_test(engine_dir, locked=True)

    def test_dual_workspace_restore_and_prune(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")
            ws_spec = ". -> target\nengine -> target"

            run_cargo_test(repo)
            run_cargo_test(repo / "engine")
            self.assertEqual(rdc.main(["prune", "--repo-root", str(repo), "--workspaces", ws_spec]), 0)

            root_manifest = json.loads((repo / "target" / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            eng_manifest = json.loads((repo / "engine" / "target" / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertEqual(set(root_manifest["crates"].keys()), {"ext_vendor"})
            self.assertEqual(
                set(eng_manifest["crates"].keys()),
                {"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two"},
            )

            # Bump all source mtimes and restore both workspaces at once
            bump_all_source_mtimes(repo, int(time.time()) + 120)
            self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", ws_spec]), 0)
            _, err_root = run_cargo_test(repo, locked=True)
            _, err_eng = run_cargo_test(repo / "engine", locked=True)
            self.assertNotIn("ext_vendor", compiled_crates(err_root))
            self.assertTrue(
                compiled_crates(err_eng).isdisjoint({"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two"})
            )

    def test_partial_workspace_job_tracks_unbuilt_vendor_without_false_invalidation(self):
        """Mirrors engine-play-tests building `-p nvf-play` while `nvforever` depends on `wgpu-ffx`."""
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")
            # Add a second workspace member `other_app` depending on a vendor crate `unused_vendor`
            write_file(
                repo / "engine" / "vendor" / "unused_vendor" / "Cargo.toml",
                '[package]\nname = "unused_vendor"\nversion = "0.1.0"\nedition = "2021"\n',
            )
            write_file(
                repo / "engine" / "vendor" / "unused_vendor" / "src" / "lib.rs",
                "pub fn unused() -> u32 { 99 }\n",
            )
            write_file(
                repo / "engine" / "other_app" / "Cargo.toml",
                '[package]\nname = "other_app"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\nunused_vendor = { path = "../vendor/unused_vendor" }\n',
            )
            write_file(
                repo / "engine" / "other_app" / "src" / "lib.rs",
                "pub fn other() -> u32 { unused_vendor::unused() }\n",
            )
            eng_toml = repo / "engine" / "Cargo.toml"
            eng_toml.write_text(
                eng_toml.read_text(encoding="utf-8")
                .replace('members = ["app"]', 'members = ["app", "other_app"]')
                .replace(
                    '"vendor/multi/sub_two"]',
                    '"vendor/multi/sub_two", "vendor/unused_vendor"]',
                ),
                encoding="utf-8",
            )

            engine_dir = repo / "engine"
            target_dir = engine_dir / "target"
            archive = tmp_path / "partial.tar"

            # Build ONLY `-p app` (so `unused_vendor` is never compiled)
            run_cargo_test(engine_dir, package="app")
            self.assertEqual(rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            manifest = json.loads((target_dir / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertNotIn("unused_vendor", manifest["crates"])
            self.assertIn("unused_vendor", manifest["unbuilt"])
            pack_tar(target_dir, archive)

            # Restore after mtime bump -> must report cache-valid=true and rebuild ZERO vendor crates
            shutil.rmtree(target_dir)
            bump_all_source_mtimes(repo, int(time.time()) + 120)
            unpack_tar(archive, engine_dir)
            gh_out = tmp_path / "restore_out.txt"
            with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}):
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            self.assertIn("cache-valid=true", gh_out.read_text(encoding="utf-8"))
            _, err = run_cargo_test(engine_dir, locked=True, package="app")
            self.assertTrue(
                compiled_crates(err).isdisjoint({"ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two", "unused_vendor"}),
                f"unexpected vendor rebuild on partial-workspace restore: {compiled_crates(err)}",
            )

            # Planting stray artifacts for an unbuilt package must fail closed (`cache-valid=false`).
            shutil.rmtree(target_dir)
            unpack_tar(archive, engine_dir)
            profs = rdc.iter_profile_dirs(target_dir)
            self.assertTrue(profs)
            write_file(profs[0] / "deps" / "libunused_vendor-deadbeef.rlib", "stray")
            gh_out2 = tmp_path / "restore_out2.txt"
            with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out2)}):
                self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            self.assertIn("cache-valid=false", gh_out2.read_text(encoding="utf-8"))
            self.assertFalse((profs[0] / "deps" / "libunused_vendor-deadbeef.rlib").exists())

    def test_no_rerun_if_changed_build_script_preserves_precalculated_witness(self):
        """Mirrors engine/vendor/naga and wgpu-hal whose build.rs emits no rerun-if-changed."""
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")
            # Add a vendored crate whose build.rs emits cfg flags WITHOUT cargo:rerun-if-changed.
            write_file(
                repo / "engine" / "vendor" / "no_rerun_cfg" / "Cargo.toml",
                '[package]\nname = "no_rerun_cfg"\nversion = "0.1.0"\nedition = "2021"\n',
            )
            write_file(
                repo / "engine" / "vendor" / "no_rerun_cfg" / "build.rs",
                'fn main() {\n    println!("cargo:rustc-check-cfg=cfg(custom_alias)");\n    println!("cargo:rustc-cfg=custom_alias");\n}\n',
            )
            write_file(
                repo / "engine" / "vendor" / "no_rerun_cfg" / "src" / "target" / "mod.rs",
                "#[cfg(custom_alias)]\npub fn alias_val() -> u32 { 42 }\n",
            )
            write_file(
                repo / "engine" / "vendor" / "no_rerun_cfg" / "src" / "lib.rs",
                "mod target;\npub use target::alias_val;\n",
            )
            eng_toml = repo / "engine" / "Cargo.toml"
            eng_toml.write_text(
                eng_toml.read_text(encoding="utf-8").replace(
                    '"vendor/multi/sub_two"]',
                    '"vendor/multi/sub_two", "vendor/no_rerun_cfg"]',
                ),
                encoding="utf-8",
            )
            app_toml = repo / "engine" / "app" / "Cargo.toml"
            app_toml.write_text(
                app_toml.read_text(encoding="utf-8")
                + 'no_rerun_cfg = { path = "../vendor/no_rerun_cfg" }\n',
                encoding="utf-8",
            )
            app_rs = repo / "engine" / "app" / "src" / "lib.rs"
            app_rs.write_text(
                app_rs.read_text(encoding="utf-8").replace(
                    'sub_one::one() + sub_two::two()',
                    'sub_one::one() + sub_two::two() + no_rerun_cfg::alias_val()',
                ),
                encoding="utf-8",
            )

            # Backdate initial checkout files by 5s (just like actions/checkout finishes before cargo compiles).
            bump_all_source_mtimes(repo, int(time.time()) - 5)
            # Place the Precalculated witness under a nested `src/target/` module to verify nested
            # `target` source directories are hashed and validated alongside the witness.
            witness_src = repo / "engine" / "vendor" / "no_rerun_cfg" / "src" / "target" / "mod.rs"
            witness_ns = (int(time.time()) - 4) * 1_000_000_000 + 345_678_900
            os.utime(witness_src, ns=(witness_ns, witness_ns))

            engine_dir = repo / "engine"
            target_dir = engine_dir / "target"
            archive = tmp_path / "precalc.tar"

            out1, _ = run_cargo_test(engine_dir)
            self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:45", out1)
            self.assertEqual(rdc.main(["prune", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)

            manifest = json.loads((target_dir / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            pw = manifest["crates"]["no_rerun_cfg"].get("precalc_witness")
            self.assertIsInstance(pw, dict)
            self.assertEqual(pw["rel"], "src/target/mod.rs")
            pack_tar(target_dir, archive)

            # Top-level unhashed `<vendor>/target/...` and `.git/...` must never be accepted as witnesses.
            pkg_root = repo / "engine" / "vendor" / "no_rerun_cfg"
            write_file(pkg_root / "target" / "stale.rs", "pub fn x() {}\n")
            self.assertIsNone(rdc._resolve_witness_file(pkg_root, "target/stale.rs", vendor_dir=pkg_root))
            shutil.rmtree(pkg_root / "target")

            # Simulate fresh checkout (+120s mtime) -> restore MUST preserve exact Precalculated witness
            # so Cargo does NOT re-run build.rs or recompile no_rerun_cfg!
            shutil.rmtree(target_dir)
            bump_all_source_mtimes(repo, int(time.time()) + 120)
            unpack_tar(archive, engine_dir)
            self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            out2, err2 = run_cargo_test(engine_dir, locked=True)
            self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:45", out2)
            self.assertNotIn(
                "no_rerun_cfg",
                compiled_crates(err2),
                f"no_rerun_cfg unexpectedly rebuilt despite Precalculated witness: {compiled_crates(err2)}",
            )

            # Backdated edit inside `src/target/mod.rs` MUST still invalidate the vendor hash & rebuild!
            write_file(witness_src, "#[cfg(custom_alias)]\npub fn alias_val() -> u32 { 77 }\n")
            os.utime(witness_src, (1577836800, 1577836800))
            shutil.rmtree(target_dir)
            unpack_tar(archive, engine_dir)
            self.assertEqual(rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target"]), 0)
            out3, err3 = run_cargo_test(engine_dir, locked=True)
            self.assertIn("SUMMARY=7:11:RS_V1:ALPHA_V1:EXTRA_PRESENT:80", out3)
            self.assertIn("no_rerun_cfg", compiled_crates(err3))


class WorkspaceLibCacheV3(unittest.TestCase):
    def test_parse_cargo_dep_info_rejects_corrupt_or_checksum_entries(self):
        import struct

        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "dep-lib-foo"
            # Valid empty dep-info
            p.write_bytes(struct.pack("<IBBI", 1, 0xFF, 1, 0) + struct.pack("<I", 0))
            self.assertEqual(rdc.parse_cargo_dep_info(p), [])

            # Valid env entry with UTF-8 key and value
            p.write_bytes(
                struct.pack("<IBBI", 1, 0xFF, 1, 0)
                + struct.pack("<II", 1, 3)
                + b"FOO"
                + struct.pack("<BI", 1, 3)
                + b"bar"
            )
            self.assertEqual(rdc.parse_cargo_dep_info(p), [])

            # Bad version
            p.write_bytes(struct.pack("<IBBI", 2, 0xFF, 1, 0) + struct.pack("<I", 0))
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

            # Unknown path type (3)
            raw = b"src/lib.rs"
            p.write_bytes(
                struct.pack("<IBBI", 1, 0xFF, 1, 1)
                + struct.pack("<BI", 3, len(raw))
                + raw
                + b"\x00"
                + struct.pack("<I", 0)
            )
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

            # Non-zero checksum flag must fail closed
            p.write_bytes(
                struct.pack("<IBBI", 1, 0xFF, 1, 1)
                + struct.pack("<BI", 0, len(raw))
                + raw
                + b"\x01"
                + struct.pack("<I", 0)
            )
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

            # Invalid UTF-8 in env key must fail closed (L1)
            p.write_bytes(
                struct.pack("<IBBI", 1, 0xFF, 1, 0)
                + struct.pack("<II", 1, 2)
                + b"\xff\xfe"
                + b"\x00"
            )
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

            # Invalid UTF-8 in env value must fail closed (L1)
            p.write_bytes(
                struct.pack("<IBBI", 1, 0xFF, 1, 0)
                + struct.pack("<II", 1, 3)
                + b"KEY"
                + struct.pack("<BI", 1, 2)
                + b"\xff\xfe"
            )
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

            # Truncated env value must fail closed (L1)
            p.write_bytes(
                struct.pack("<IBBI", 1, 0xFF, 1, 0)
                + struct.pack("<II", 1, 3)
                + b"KEY"
                + struct.pack("<BI", 1, 5)
                + b"ab"
            )
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

            # Trailing bytes must fail closed
            p.write_bytes(struct.pack("<IBBI", 1, 0xFF, 1, 0) + struct.pack("<I", 0) + b"\x00")
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.parse_cargo_dep_info(p)

    def test_watched_directory_hash_includes_empty_dirs_and_target_subdir(self):
        with tempfile.TemporaryDirectory() as tmp:
            wdir = Path(tmp) / "watched"
            wdir.mkdir()
            h_empty = rdc.hash_watched_directory_tree(wdir)

            # Adding an empty directory must change the watched-dir digest (M4).
            (wdir / "empty_sub").mkdir()
            h_with_sub = rdc.hash_watched_directory_tree(wdir)
            self.assertNotEqual(h_empty, h_with_sub)

            # Adding a file inside `target/` under a watched dir must NOT be skipped (M4).
            write_file(wdir / "target" / "payload.wit", "package a:b;")
            h_with_target = rdc.hash_watched_directory_tree(wdir)
            self.assertNotEqual(h_with_sub, h_with_target)

            # `.git` inside a watched dir must fail closed (M4).
            (wdir / ".GIT").mkdir()
            with self.assertRaises(rdc.UnsafeVendorTreeError):
                rdc.hash_watched_directory_tree(wdir)

    def test_windows_path_validation_rejects_git_aliases_drives_and_link_dotdot(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            write_file(repo / "real.rs", "pub fn x() {}\n")
            write_file(repo / ".git", "gitdir: /fake\n")

            # Repo-relative validator rejects drives, roots, ADS, and Git trailing-dot/space aliases (M5).
            for bad_rel in (".GIT/HEAD", ".git.", ".git ", "sub/.git.", "file:ads", "C:foo", "C:/foo", "//?/C:/foo"):
                self.assertIsNone(rdc._resolve_repo_rel_path(repo, bad_rel), f"should reject {bad_rel!r}")
            self.assertIsNotNone(rdc._resolve_repo_rel_path(repo, "real.rs"))

            # Witness resolver also rejects .GIT, .git., .git , and NTFS ADS (M5).
            for bad_w in (".GIT", ".git.", ".git ", "src/.git.", "src/file:stream"):
                self.assertIsNone(rdc._resolve_witness_file(repo, bad_w, vendor_dir=repo), f"witness should reject {bad_w!r}")

            # On Windows, confirm `.git.` actually aliases `.git` via samefile and is still rejected!
            if os.name == "nt":
                alias = Path(str(repo / ".git."))
                if alias.exists():
                    self.assertTrue(os.path.samefile(repo / ".git", alias))
                self.assertIsNone(rdc._resolve_repo_rel_path(repo, ".git."))
                with self.assertRaises(rdc.UncacheableCrateError):
                    rdc._resolve_dep_path_no_link_traversal(repo / "a" / "b", "../../.git.")

            # Raw traversal validator rejects .GIT, .git., .git , ADS, C:foo, non-canonical/device namespace paths, and link/.. before normpath (M5).
            for bad in (
                ".GIT/HEAD",
                ".git.",
                ".git ",
                "sub/.Git/config",
                "foo:bar",
                "C:foo",
                "\\\\.\\C:\\foo",
                "\\\\?\\UNC\\server\\share\\foo",
                "\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\foo",
                "\\\\?\\C:\\repo\\..\\real.rs",
                "\\\\?\\C:\\repo\\.git.",
                "\\\\?\\C:\\repo\\sub/real.rs",
                "\\\\?\\C:foo",
                "//?/C:/foo",
            ):
                with self.assertRaises(rdc.UncacheableCrateError, msg=f"should reject {bad!r}"):
                    rdc._resolve_dep_path_no_link_traversal(repo, bad)

            # Platform-independent lexical regression coverage for `_unwrap_windows_verbatim_drive_path`
            # and Windows reserved DOS device names (patching `rdc.Path` to `PureWindowsPath` so
            # this runs cleanly on POSIX Python 3.11 without raising `NotImplementedError`).
            from pathlib import PureWindowsPath

            with (
                mock.patch.object(rdc.os, "name", "nt"),
                mock.patch.object(rdc, "Path", PureWindowsPath),
            ):
                self.assertIsNotNone(
                    rdc._unwrap_windows_verbatim_drive_path("\\\\?\\D:\\a\\NVForever\\schemas\\codemod\\wit\\world.wit")
                )
                for bad_lex in (
                    "\\\\?\\D:\\a\\NUL",
                    "\\\\?\\D:\\a\\nul.txt",
                    "\\\\?\\D:\\a\\CONIN$",
                    "\\\\?\\D:\\a\\conout$.txt",
                    "\\\\?\\D:\\a\\COM\u00b9",
                    "\\\\?\\D:\\a\\LPT\u00b3.wit",
                    "\\\\?\\D:\\a\\AUX .txt",
                    "\\\\?\\UNC\\server\\share\\world.wit",
                    "\\\\.\\D:\\a\\world.wit",
                    "\\\\?\\D:\\a\\..\\world.wit",
                    "\\\\?\\D:\\a\\.git.\\HEAD",
                ):
                    self.assertIsNone(
                        rdc._unwrap_windows_verbatim_drive_path(bad_lex),
                        f"should reject lexical verbatim path {bad_lex!r}",
                    )
                for bad_dos in ("NUL", "CON.txt", "CONIN$", "conout$.rs", "COM1", "LPT\u00b2.rs"):
                    self.assertTrue(
                        rdc._is_unsafe_path_component(bad_dos),
                        f"should reject Windows reserved device component {bad_dos!r}",
                    )

            # On POSIX, normal filenames like `aux.rs` remain valid while `\\?\` stays rejected.
            with mock.patch.object(rdc.os, "name", "posix"):
                self.assertFalse(rdc._is_unsafe_path_component("aux.rs"))
                with self.assertRaises(rdc.UncacheableCrateError):
                    rdc._resolve_dep_path_no_link_traversal(repo, "\\\\?\\C:\\foo")

            if os.name == "nt":
                import struct

                verbatim_real = f"\\\\?\\{repo.resolve()}\\real.rs"
                self.assertEqual(
                    rdc._resolve_dep_path_no_link_traversal(repo, verbatim_real),
                    repo.resolve() / "real.rs",
                )
                # Verbatim path referencing `.git`, `.git.`, or reserved DOS devices must still fail closed.
                for bad_verb in (
                    f"\\\\?\\{repo.resolve()}\\.git",
                    f"\\\\?\\{repo.resolve()}\\.git.",
                    f"\\\\?\\{repo.resolve()}\\.GIT\\HEAD",
                    f"\\\\?\\{repo.resolve()}\\NUL",
                    f"\\\\?\\{repo.resolve()}\\CONIN$",
                    f"\\\\?\\{repo.resolve()}\\conout$.txt",
                    "NUL",
                    "CONIN$",
                ):
                    with self.assertRaises(rdc.UncacheableCrateError):
                        rdc._resolve_dep_path_no_link_traversal(repo, bad_verb)

                # End-to-end `collect_pkg_external_deps` check with real binary `dep-lib-wit_demo`
                # containing a verbatim Windows `\\?\<Drive>:\...` path inside `repo/schemas/wit.wit`
                # (accepted into `extra_files`) vs outside `repo` (rejected fail-closed).
                ws = repo / "engine"
                pkg_dir = repo / "crates" / "wit_demo"
                target = ws / "target"
                write_file(pkg_dir / "Cargo.toml", '[package]\nname="wit_demo"\nversion="0.1.0"\n')
                wit_file = repo / "schemas" / "wit.wit"
                write_file(wit_file, "package demo:api;\n")
                outside_file = Path(tmp) / "outside_secret.wit"
                write_file(outside_file, "secret\n")
                fp = target / "release" / "build" / "wit_demo" / "1111111111111111" / "fingerprint"
                fp.mkdir(parents=True)
                write_file(fp / "lib-wit_demo", "ok")
                write_file(fp / "lib-wit_demo.json", "{}")
                pkg = {"id": "wit_demo", "name": "wit_demo", "manifest_path": str(pkg_dir / "Cargo.toml"), "targets": []}

                def write_dep_info_with_path(pstr: str) -> None:
                    raw = pstr.encode("utf-8")
                    (fp / "dep-lib-wit_demo").write_bytes(
                        struct.pack("<IBBI", 1, 0xFF, 1, 1)
                        + struct.pack("<BI", 1, len(raw))
                        + raw
                        + b"\x00"
                        + struct.pack("<I", 0)
                    )

                write_dep_info_with_path(f"\\\\?\\{wit_file.resolve()}")
                ex_f, ex_d, ab = rdc.collect_pkg_external_deps(target, pkg, ws, repo)
                self.assertEqual(ex_f, {"schemas/wit.wit": rdc.hash_regular_file(wit_file)})
                self.assertEqual((ex_d, ab), ({}, []))

                write_dep_info_with_path(f"\\\\?\\{outside_file.resolve()}")
                with self.assertRaises(rdc.UncacheableCrateError):
                    rdc.collect_pkg_external_deps(target, pkg, ws, repo)

                # Native Windows in-package reserved DOS device (`\\?\<pkg_dir>\NUL`) must fail closed!
                write_dep_info_with_path(f"\\\\?\\{pkg_dir.resolve()}\\NUL")
                with self.assertRaises(rdc.UncacheableCrateError):
                    rdc.collect_pkg_external_deps(target, pkg, ws, repo)

            # Symlink/junction followed by `..` (or inside a verbatim path) must be caught!
            target_dir = Path(tmp) / "outside"
            target_dir.mkdir()
            link_dir = repo / "link_sub"
            link_created = False
            try:
                os.symlink(target_dir, link_dir, target_is_directory=True)
                link_created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(link_dir), str(target_dir)],
                        capture_output=True,
                        text=True,
                    )
                    link_created = res.returncode == 0
            if link_created:
                with self.assertRaises(rdc.UncacheableCrateError):
                    rdc._resolve_dep_path_no_link_traversal(repo, "link_sub/../real.rs")
                if os.name == "nt":
                    with self.assertRaises(rdc.UncacheableCrateError):
                        rdc._resolve_dep_path_no_link_traversal(repo, f"\\\\?\\{link_dir}\\file.rs")

    def test_legacy_lib_only_pruning_binds_to_fingerprint_hashes(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "target"
            rel = target / "release"
            fp = rel / ".fingerprint"
            deps = rel / "deps"
            for d in (
                fp / "my_ws-1111111111111111",
                fp / "my_ws-2222222222222222",
                fp / "my_ws-3333333333333333",
                fp / "liberty-4444444444444444",
                fp / "my_macro-5555555555555555",
                deps,
            ):
                d.mkdir(parents=True, exist_ok=True)

            # Retained lib unit (custom lib name `custom_ws`) + build-script unit + proc-macro
            write_file(fp / "my_ws-1111111111111111" / "lib-custom_ws", "fp")
            write_file(fp / "my_ws-2222222222222222" / "build-script-build_script_build", "fp")
            write_file(fp / "my_ws-3333333333333333" / "test-lib-custom_ws", "fp")
            write_file(fp / "liberty-4444444444444444" / "bin-liberty", "fp")
            write_file(fp / "my_macro-5555555555555555" / "lib-my_macro", "fp")

            # Retained lib/build-script/proc-macro deps files
            write_file(deps / "libcustom_ws-1111111111111111.rlib", "rlib")
            write_file(deps / "libcustom_ws-1111111111111111.rmeta", "rmeta")
            write_file(deps / "build_script_build-2222222222222222.exe", "bs")
            write_file(deps / "my_macro-5555555555555555.dll", "dll")

            # Must be pruned: test metadata, liberty bin exe & extensionless bin, fake .exe for lib hash
            write_file(deps / "custom_ws-3333333333333333.rmeta", "test-rmeta")
            write_file(deps / "custom_ws-3333333333333333.d", "test-d")
            write_file(deps / "liberty-4444444444444444.exe", "bin-exe")
            write_file(deps / "liberty-4444444444444444", "bin-raw")
            write_file(deps / "libcustom_ws-1111111111111111.exe", "bad-exe")

            lib_pkgs = [
                {"name": "my_ws", "targets": [{"name": "custom_ws", "kind": ["lib"]}]},
                {"name": "liberty", "targets": [{"name": "liberty", "kind": ["bin"]}]},
                {"name": "my_macro", "targets": [{"name": "my_macro", "kind": ["proc-macro"]}]},
            ]
            rdc.clean_target_dir(target, [], lib_only_pkgs=lib_pkgs)

            self.assertTrue((deps / "libcustom_ws-1111111111111111.rlib").is_file())
            self.assertTrue((deps / "libcustom_ws-1111111111111111.rmeta").is_file())
            self.assertTrue((deps / "build_script_build-2222222222222222.exe").is_file())
            self.assertTrue((deps / "my_macro-5555555555555555.dll").is_file())
            self.assertFalse((deps / "custom_ws-3333333333333333.rmeta").exists())
            self.assertFalse((deps / "custom_ws-3333333333333333.d").exists())
            self.assertFalse((deps / "liberty-4444444444444444.exe").exists())
            self.assertFalse((deps / "liberty-4444444444444444").exists())
            self.assertFalse((deps / "libcustom_ws-1111111111111111.exe").exists())

            # M6 collision regression: when an external package shares the `liberty` stem with
            # a workspace binary in BOTH legacy and Cargo 1.101 layouts, ambiguous artifacts are removed!
            fp_col = fp / "liberty-4444444444444444"
            fp_col.mkdir(parents=True, exist_ok=True)
            write_file(fp_col / "bin-liberty", "fp")
            write_file(deps / "liberty-4444444444444444.exe", "bin-exe")
            b101 = rel / "build" / "liberty" / "4444444444444444" / "fingerprint"
            b101.mkdir(parents=True, exist_ok=True)
            write_file(b101 / "bin-liberty", "fp")
            ext_liberty = [{"name": "liberty", "targets": [{"name": "liberty", "kind": ["lib"]}]}]
            ws_liberty = [{"name": "liberty", "targets": [{"name": "liberty", "kind": ["bin"]}]}]
            rdc.clean_target_dir(target, ext_liberty, lib_only_pkgs=ws_liberty)
            self.assertFalse(fp_col.exists())
            self.assertFalse((deps / "liberty-4444444444444444.exe").exists())
            self.assertFalse((rel / "build" / "liberty").exists())

    def test_clean_cargo_home_rejects_linked_registry_parent(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            sentinel_dir = tmp_path / "external_sentinel"
            write_file(sentinel_dir / "keep-1.0.0" / "sentinel.txt", "DO_NOT_DELETE")
            chome = tmp_path / "cargo_home"
            reg_src = chome / "registry" / "src"
            reg_src.mkdir(parents=True)
            linked_idx = reg_src / "index.crates.io-linked"

            link_created = False
            try:
                os.symlink(sentinel_dir, linked_idx, target_is_directory=True)
                link_created = True
            except OSError:
                if os.name == "nt":
                    res = subprocess.run(
                        ["cmd", "/c", "mklink", "/J", str(linked_idx), str(sentinel_dir)],
                        capture_output=True,
                        text=True,
                    )
                    link_created = res.returncode == 0
            if not link_created:
                self.skipTest("platform did not permit creating symlink or junction")

            with mock.patch.dict(os.environ, {"CARGO_HOME": str(chome)}):
                with self.assertRaises(rdc.UnsafeTargetPathError):
                    rdc.clean_cargo_home([{"name": "other", "version": "1.0.0"}])
            self.assertTrue((sentinel_dir / "keep-1.0.0" / "sentinel.txt").is_file())

    def test_target_and_cargo_home_ownership_and_malformed_metadata_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = tmp_path / "repo"
            ws = repo / "engine"
            pkg_dir = ws / "demo"
            target = ws / "target"
            chome = tmp_path / "cargo_home"
            write_file(pkg_dir / "Cargo.toml", '[package]\nname="demo"\nversion="0.1.0"\n')
            write_file(target / "inputs" / "data.bin", "raw")
            write_file(chome / "custom.txt", "host-secret")
            write_file(target / "release" / "build" / "unretained" / "0123456789abcdef" / "out" / "g.rs", "x")
            write_file(target / "release" / "build" / "demo" / "0123456789abcdef" / "out" / "g.rs", "x")

            pkg = {"id": "demo", "name": "demo", "manifest_path": str(pkg_dir / "Cargo.toml"), "targets": []}
            fp = target / "release" / "build" / "demo" / "1111111111111111" / "fingerprint"
            fp.mkdir(parents=True)
            write_file(fp / "run-build-script-build-script-build", "ok")

            def run_with_json(content: str):
                write_file(fp / "run-build-script-build-script-build.json", content)
                with mock.patch.dict(os.environ, {"CARGO_HOME": str(chome)}):
                    return rdc.collect_pkg_external_deps(target, pkg, ws, repo)

            # H4: Arbitrary target/ path must fail closed.
            with self.assertRaises(rdc.UncacheableCrateError):
                run_with_json(
                    json.dumps({"local": [{"RerunIfChanged": {"paths": [str(target / "inputs" / "data.bin")]}}]})
                )

            # H4: Arbitrary CARGO_HOME file outside registry/src or git/checkouts must fail closed.
            with self.assertRaises(rdc.UncacheableCrateError):
                run_with_json(
                    json.dumps({"local": [{"RerunIfChanged": {"paths": [str(chome / "custom.txt")]}}]})
                )

            # H4: Cross-package target OUT_DIR (owned by another package, even if retained) must fail closed.
            with self.assertRaises(rdc.UncacheableCrateError):
                run_with_json(
                    json.dumps(
                        {
                            "local": [
                                {
                                    "RerunIfChanged": {
                                        "paths": [
                                            str(
                                                target
                                                / "release"
                                                / "build"
                                                / "unretained"
                                                / "0123456789abcdef"
                                                / "out"
                                                / "g.rs"
                                            )
                                        ]
                                    }
                                }
                            ]
                        }
                    )
                )

            # H4 positive control: Same-package target OUT_DIR passes.
            ex_f, ex_d, ab = run_with_json(
                json.dumps(
                    {
                        "local": [
                            {
                                "RerunIfChanged": {
                                    "paths": [
                                        str(
                                            target
                                            / "release"
                                            / "build"
                                            / "demo"
                                            / "0123456789abcdef"
                                            / "out"
                                            / "g.rs"
                                        )
                                    ]
                                }
                            }
                        ]
                    }
                )
            )
            self.assertEqual((ex_f, ex_d, ab), ({}, {}, []))

            # H4 residual regression: custom `[lib] name = "maker"` on distinct package `reader`
            # must NOT impersonate `maker`'s generated OUT_DIR owner (`build/maker/<hash>/out/gen.rs`)!
            maker_dir = ws / "maker"
            reader_dir = ws / "reader"
            write_file(maker_dir / "Cargo.toml", '[package]\nname="maker"\nversion="0.1.0"\n[lib]\nname="maker_lib"\n')
            write_file(reader_dir / "Cargo.toml", '[package]\nname="reader"\nversion="0.1.0"\n[lib]\nname="maker"\n')
            maker_out = target / "release" / "build" / "maker" / "0123456789abcdef" / "out" / "gen.rs"
            write_file(maker_out, "pub const X: u32 = 1;\n")
            reader_fp = target / "release" / "build" / "reader" / "2222222222222222" / "fingerprint"
            reader_fp.mkdir(parents=True, exist_ok=True)
            write_file(reader_fp / "run-build-script-build-script-build", "ok")
            write_file(
                reader_fp / "run-build-script-build-script-build.json",
                json.dumps({"local": [{"RerunIfChanged": {"paths": [str(maker_out)]}}]}),
            )
            reader_pkg = {
                "id": "reader",
                "name": "reader",
                "manifest_path": str(reader_dir / "Cargo.toml"),
                "targets": [{"name": "maker", "kind": ["lib"]}],
            }
            with mock.patch.dict(os.environ, {"CARGO_HOME": str(chome)}):
                with self.assertRaises(rdc.UncacheableCrateError):
                    rdc.collect_pkg_external_deps(target, reader_pkg, ws, repo)

            # And workspace-to-workspace stem collision (`maker` vs `reader([lib] name = "maker")`)
            # must conservatively exclude both packages in `cmd_prune`!
            maker_pkg = {
                "id": "maker",
                "name": "maker",
                "manifest_path": str(maker_dir / "Cargo.toml"),
                "targets": [{"name": "maker_lib", "kind": ["lib"]}],
            }
            col_info = {
                "external": [],
                "vendor": [],
                "project": [maker_pkg, reader_pkg],
                "pkg_by_id": {"maker": maker_pkg, "reader": reader_pkg},
                "rev_deps": {},
            }
            with mock.patch.object(rdc, "classify_workspace", return_value=col_info):
                rc_col = rdc.main(
                    ["prune", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"]
                )
            self.assertEqual(rc_col, 0)
            self.assertFalse((target / "release" / "build" / "maker").exists())
            self.assertFalse((target / "release" / "build" / "reader").exists())
            col_manifest = json.loads((target / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertIn("maker", col_manifest.get("uncacheable", []))
            self.assertIn("reader", col_manifest.get("uncacheable", []))
            self.assertEqual(col_manifest["crates"], {})

            # Recreate `demo` fingerprint for M1 checks below.
            fp.mkdir(parents=True, exist_ok=True)
            write_file(fp / "run-build-script-build-script-build", "ok")

            # M1: Malformed JSON array, null `local`, missing marker/json must raise UncacheableCrateError.
            for bad_json in ("[]", '{"local": null}', '{"local": [{"UnknownKey": 1}]}', "{}"):
                with self.assertRaises(rdc.UncacheableCrateError):
                    run_with_json(bad_json)

            (fp / "run-build-script-build-script-build.json").unlink()
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.collect_pkg_external_deps(target, pkg, ws, repo)

            # M1: Orphan compile `dep-lib-demo` without `lib-demo` marker + `.json` must fail closed.
            import struct

            shutil.rmtree(fp)
            fp.mkdir(parents=True)
            (fp / "dep-lib-demo").write_bytes(struct.pack("<IBBI", 1, 0xFF, 1, 0) + struct.pack("<I", 0))
            self.assertFalse(rdc.is_cacheable_lib_fingerprint_dir(fp))
            with self.assertRaises(rdc.UncacheableCrateError):
                rdc.collect_pkg_external_deps(target, pkg, ws, repo)

    def test_mode_mismatch_incomplete_inventory_and_nested_mtimes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = tmp_path / "repo"
            ws = repo / "engine"
            target = ws / "target"
            parent_dir = ws / "parent_pkg"
            child_dir = parent_dir / "child_pkg"
            write_file(parent_dir / "Cargo.toml", '[package]\nname="parent_pkg"\nversion="0.1.0"\n')
            write_file(child_dir / "Cargo.toml", '[package]\nname="child_pkg"\nversion="0.1.0"\n')
            write_file(child_dir / "src" / "witness.rs", "pub fn w() {}\n")

            # H2: v3 caller with `cache_workspace_libs: false` manifest must invalidate project crates & return cache-valid=false!
            fp_dir = target / "release" / "build" / "parent_pkg" / "1111111111111111" / "fingerprint"
            fp_dir.mkdir(parents=True)
            write_file(fp_dir / "lib-parent_pkg", "x")
            write_file(
                target / rdc.MANIFEST_NAME,
                json.dumps({"version": rdc.MANIFEST_VERSION, "cache_workspace_libs": False, "crates": {}, "unbuilt": []}),
            )
            fake_info = {
                "external": [],
                "vendor": [],
                "project": [
                    {
                        "id": "parent_pkg",
                        "name": "parent_pkg",
                        "manifest_path": str(parent_dir / "Cargo.toml"),
                        "targets": [],
                    }
                ],
                "pkg_by_id": {
                    "parent_pkg": {
                        "id": "parent_pkg",
                        "name": "parent_pkg",
                        "manifest_path": str(parent_dir / "Cargo.toml"),
                        "targets": [],
                    }
                },
                "rev_deps": {},
            }
            gh_out = tmp_path / "gh_out_h2.txt"
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
            ):
                rc = rdc.main(
                    ["restore", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"]
                )
            self.assertEqual(rc, 0)
            self.assertIn("cache-valid=false", gh_out.read_text(encoding="utf-8"))
            self.assertFalse((target / "release" / "build" / "parent_pkg").exists())

            # M3: Parent dir (30s) + nested child dir (75s) + witness (80s) -> child & witness stay <= 30s!
            fp_p = target / "release" / "build" / "parent_pkg" / "1111111111111111" / "fingerprint"
            fp_c = target / "release" / "build" / "child_pkg" / "2222222222222222" / "fingerprint"
            fp_p.mkdir(parents=True, exist_ok=True)
            fp_c.mkdir(parents=True, exist_ok=True)
            write_file(fp_p / "lib-parent_pkg", "p")
            write_file(fp_c / "lib-child_pkg", "c")
            os.utime(fp_p / "lib-parent_pkg", (100, 100))
            os.utime(fp_c / "lib-child_pkg", (100, 100))
            os.utime(child_dir / "src" / "witness.rs", (200, 200))

            p_pkg = {"id": "p", "name": "parent_pkg", "manifest_path": str(parent_dir / "Cargo.toml"), "targets": []}
            c_pkg = {"id": "c", "name": "child_pkg", "manifest_path": str(child_dir / "Cargo.toml"), "targets": []}
            p_art = rdc.hash_pkg_artifacts(target, p_pkg)
            c_art = rdc.hash_pkg_artifacts(target, c_pkg)
            manifest_m3 = {
                "version": rdc.MANIFEST_VERSION,
                "cache_workspace_libs": True,
                "crates": {
                    "parent_pkg": {
                        "kind": "workspace",
                        "rel_dir": "engine/parent_pkg",
                        "sha256": rdc.hash_directory_tree(parent_dir),
                        "artifacts_sha256": p_art,
                        "mtime_sec": 30,
                        "extra_files": {},
                        "extra_dirs": {},
                        "absent_paths": [],
                    },
                    "child_pkg": {
                        "kind": "workspace",
                        "rel_dir": "engine/parent_pkg/child_pkg",
                        "sha256": rdc.hash_directory_tree(child_dir),
                        "artifacts_sha256": c_art,
                        "mtime_sec": 75,
                        "extra_files": {},
                        "extra_dirs": {},
                        "absent_paths": [],
                        "precalc_witness": {"rel": "src/witness.rs", "mtime_ns": 80 * 1_000_000_000},
                    },
                },
                "unbuilt": [],
            }
            write_file(target / rdc.MANIFEST_NAME, json.dumps(manifest_m3))
            info_m3 = {
                "external": [],
                "vendor": [],
                "project": [p_pkg, c_pkg],
                "pkg_by_id": {"p": p_pkg, "c": c_pkg},
                "rev_deps": {},
            }
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=info_m3),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
            ):
                rc = rdc.main(
                    ["restore", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"]
                )
            self.assertEqual(rc, 0)
            self.assertLessEqual(int((child_dir / "src" / "witness.rs").stat().st_mtime), 30)

    def test_unsafe_workspace_source_prunes_reverse_dependency_closure(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = tmp_path / "repo"
            ws = repo / "engine"
            target = ws / "target"
            base_dir = ws / "base_ws"
            top_dir = ws / "top_ws"
            write_file(base_dir / "Cargo.toml", '[package]\nname="base_ws"\nversion="0.1.0"\n')
            write_file(top_dir / "Cargo.toml", '[package]\nname="top_ws"\nversion="0.1.0"\n')
            fp_t = target / "release" / "build" / "top_ws" / "1111111111111111" / "fingerprint"
            fp_t.mkdir(parents=True)
            write_file(fp_t / "lib-top_ws", "t")

            base_pkg = {"id": "b", "name": "base_ws", "manifest_path": str(base_dir / "Cargo.toml"), "targets": []}
            top_pkg = {"id": "t", "name": "top_ws", "manifest_path": str(top_dir / "Cargo.toml"), "targets": []}
            fake_info = {
                "external": [],
                "vendor": [],
                "project": [base_pkg, top_pkg],
                "pkg_by_id": {"b": base_pkg, "t": top_pkg},
                "rev_deps": {"b": {"t"}},
            }
            real_hash = rdc.hash_directory_tree

            def fake_hash(d: Path) -> str:
                if d.resolve() == base_dir.resolve():
                    raise rdc.UnsafeVendorTreeError("mock unsafe source")
                return real_hash(d)

            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "hash_directory_tree", side_effect=fake_hash),
            ):
                rc = rdc.main(
                    ["prune", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"]
                )
            self.assertEqual(rc, 0)
            self.assertFalse((target / "release" / "build" / "top_ws").exists())
            manifest = json.loads((target / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertIn("base_ws", manifest.get("uncacheable", []))
            self.assertIn("top_ws", manifest.get("uncacheable", []))
            self.assertNotIn("top_ws", manifest["crates"])

    def test_partial_vendor_artifact_prunes_dependent_workspace_closure(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = tmp_path / "repo"
            ws = repo / "engine"
            target = ws / "target"
            v_dir = ws / "vendor" / "v_part"
            mid_dir = ws / "mid_ws"
            leaf_dir = ws / "leaf_ws"
            write_file(v_dir / "Cargo.toml", '[package]\nname="v_part"\nversion="0.1.0"\n')
            write_file(mid_dir / "Cargo.toml", '[package]\nname="mid_ws"\nversion="0.1.0"\n')
            write_file(leaf_dir / "Cargo.toml", '[package]\nname="leaf_ws"\nversion="0.1.0"\n')

            # Partial vendor artifact: `out/` exists WITHOUT a `fingerprint/` directory!
            v_out = target / "release" / "build" / "v_part" / "1111111111111111" / "out"
            v_out.mkdir(parents=True)
            write_file(v_out / "libv_part.rlib", "rlib")
            for wname in ("mid_ws", "leaf_ws"):
                wfp = target / "release" / "build" / wname / "2222222222222222" / "fingerprint"
                wfp.mkdir(parents=True)
                write_file(wfp / f"lib-{wname}", "fp")

            v_pkg = {
                "id": "v",
                "name": "v_part",
                "manifest_path": str(v_dir / "Cargo.toml"),
                "targets": [],
                "_vendor_dir": v_dir,
                "_vendor_rel": "engine/vendor/v_part",
            }
            mid_pkg = {"id": "m", "name": "mid_ws", "manifest_path": str(mid_dir / "Cargo.toml"), "targets": []}
            leaf_pkg = {"id": "l", "name": "leaf_ws", "manifest_path": str(leaf_dir / "Cargo.toml"), "targets": []}
            fake_info = {
                "external": [],
                "vendor": [v_pkg],
                "project": [mid_pkg, leaf_pkg],
                "pkg_by_id": {"v": v_pkg, "m": mid_pkg, "l": leaf_pkg},
                "rev_deps": {"v": {"m"}, "m": {"l"}},
            }
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
            ):
                rc = rdc.main(
                    ["prune", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"]
                )
            self.assertEqual(rc, 0)
            self.assertFalse((target / "release" / "build" / "v_part").exists())
            self.assertFalse((target / "release" / "build" / "mid_ws").exists())
            self.assertFalse((target / "release" / "build" / "leaf_ws").exists())
            manifest = json.loads((target / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertNotIn("v_part", manifest["crates"])
            self.assertNotIn("v_part", manifest["unbuilt"])
            self.assertIn("mid_ws", manifest.get("uncacheable", []))
            self.assertIn("leaf_ws", manifest.get("uncacheable", []))
            self.assertNotIn("mid_ws", manifest["crates"])
            self.assertNotIn("leaf_ws", manifest["crates"])

    @unittest.skipUnless(shutil.which("cargo"), "needs cargo")
    def test_v3_keys_4_level_format_and_restore_keys(self):
        with tempfile.TemporaryDirectory() as tmp:
            gh_out_ws = Path(tmp) / "gh_out_ws.txt"
            with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out_ws)}):
                rc = rdc.main(
                    [
                        "keys",
                        "--repo-root",
                        str(ROOT),
                        "--workspaces",
                        "engine -> target",
                        "--job",
                        "engine",
                        "--cache-workspace-libs",
                    ]
                )
            self.assertEqual(rc, 0)
            out_ws = gh_out_ws.read_text(encoding="utf-8")
            self.assertIn("key=v3-dep-engine-", out_ws)
            self.assertIn("workspace-hash=", out_ws)
            m = re.search(r"restore-keys<<__NVF_EOF__\n(.*?)\n__NVF_EOF__", out_ws, re.S)
            self.assertIsNotNone(m)
            lines = m.group(1).splitlines()
            self.assertEqual(len(lines), 3)
            self.assertTrue(lines[0].startswith(lines[1]))
            self.assertTrue(lines[1].startswith(lines[2]))

            # Vendor-only mode must use a distinct fresh namespace (`v3v-dep-...`, M7).
            gh_out_v = Path(tmp) / "gh_out_v.txt"
            with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out_v)}):
                rc_v = rdc.main(
                    [
                        "keys",
                        "--repo-root",
                        str(ROOT),
                        "--workspaces",
                        "engine -> target",
                        "--job",
                        "engine",
                    ]
                )
            self.assertEqual(rc_v, 0)
            out_v = gh_out_v.read_text(encoding="utf-8")
            self.assertIn("key=v3v-dep-engine-", out_v)
            self.assertNotIn("workspace-hash=", out_v)

    @unittest.skipUnless(shutil.which("cargo"), "needs cargo")
    def test_v3_workspace_lib_lifecycle_and_soundness(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            repo = make_fixture_repo(tmp_path / "repo")

            # Add an external schema file AND an external watched WIT directory (`schemas/wit_dir`).
            write_file(repo / "schemas" / "data.txt", "SCHEMA_V1")
            write_file(repo / "schemas" / "wit_dir" / "a.wit", "package a:b;")

            # Add `engine/mid_lib` (workspace library) with:
            # - `include_str!("../../../schemas/data.txt")` (external file dep!)
            # - `build.rs` watching `specs` (in-crate dir), `../../schemas/wit_dir` (external dir, H1!),
            #   and `cargo:rerun-if-env-changed=NVF_V3_FLAG`.
            write_file(repo / "engine" / "mid_lib" / "specs" / "item.txt", "SPEC_V1")
            write_file(
                repo / "engine" / "mid_lib" / "Cargo.toml",
                '[package]\nname = "mid_lib"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\nshared_proj = { path = "../../crates/shared_proj" }\n',
            )
            write_file(
                repo / "engine" / "mid_lib" / "build.rs",
                'use std::{env, fs, path::Path};\n'
                'fn main() {\n'
                '    println!("cargo:rerun-if-changed=specs");\n'
                '    println!("cargo:rerun-if-changed=specs/item.txt");\n'
                '    println!("cargo:rerun-if-changed=../../schemas/wit_dir");\n'
                '    println!("cargo:rerun-if-env-changed=NVF_V3_FLAG");\n'
                '    let spec = fs::read_to_string("specs/item.txt").unwrap();\n'
                '    let flag = env::var("NVF_V3_FLAG").unwrap_or_else(|_| "DEFAULT".into());\n'
                '    let mut wits: Vec<String> = fs::read_dir("../../schemas/wit_dir").unwrap()\n'
                '        .filter_map(|e| e.ok().map(|x| x.file_name().to_string_lossy().into_owned())).collect();\n'
                '    wits.sort();\n'
                '    let wit_list = wits.join(",");\n'
                '    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("mid_gen.rs");\n'
                '    fs::write(out, format!("pub const SPEC: &str = {spec:?};\\npub const FLAG: &str = {flag:?};\\npub const WITS: &str = {wit_list:?};\\n")).unwrap();\n'
                '}\n',
            )
            write_file(
                repo / "engine" / "mid_lib" / "src" / "lib.rs",
                'include!(concat!(env!("OUT_DIR"), "/mid_gen.rs"));\n'
                'pub const SCHEMA: &str = include_str!("../../../schemas/data.txt");\n'
                'pub fn mid_val() -> String { format!("{}:{}:{}:{}:{}", shared_proj::shared_val(), SCHEMA, SPEC, FLAG, WITS) }\n',
            )

            # Add a `.git/HEAD` reader crate (`git_leaf`) AND a dependent (`git_consumer`, L3)
            # to prove transitive reverse-dependency exclusion while `app` remains clean.
            write_file(repo / ".git" / "HEAD", "ref: refs/heads/main\n")
            write_file(
                repo / "engine" / "git_leaf" / "Cargo.toml",
                '[package]\nname = "git_leaf"\nversion = "0.1.0"\nedition = "2021"\n',
            )
            write_file(
                repo / "engine" / "git_leaf" / "build.rs",
                'fn main() {\n'
                '    println!("cargo:rerun-if-changed=../../.git/HEAD");\n'
                '}\n',
            )
            write_file(
                repo / "engine" / "git_leaf" / "src" / "lib.rs",
                'pub fn git_tag() -> &\'static str { "G" }\n',
            )
            write_file(
                repo / "engine" / "git_consumer" / "Cargo.toml",
                '[package]\nname = "git_consumer"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\ngit_leaf = { path = "../git_leaf" }\n',
            )
            write_file(
                repo / "engine" / "git_consumer" / "src" / "lib.rs",
                'pub fn tag() -> &\'static str { git_leaf::git_tag() }\n',
            )

            # Update engine/Cargo.toml (`app` depends on `mid_lib`; `git_consumer` depends on `git_leaf`).
            write_file(
                repo / "engine" / "Cargo.toml",
                '[workspace]\nresolver = "2"\nmembers = ["mid_lib", "git_leaf", "git_consumer", "app"]\n'
                'exclude = ["vendor/patched_a", "vendor/patched_b", "vendor/multi/sub_one", "vendor/multi/sub_two"]\n\n'
                '[workspace.dependencies]\n'
                'shared_proj = { path = "../crates/shared_proj" }\n',
            )
            write_file(
                repo / "engine" / "app" / "Cargo.toml",
                '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[dependencies]\n'
                'mid_lib = { path = "../mid_lib" }\n'
                'ext_vendor = { path = "../../vendor/ext_vendor" }\n'
                'patched_b = { path = "../vendor/patched_b" }\n'
                'sub_one = { path = "../vendor/multi/sub_one" }\n'
                'sub_two = { path = "../vendor/multi/sub_two" }\n',
            )
            write_file(
                repo / "engine" / "app" / "src" / "lib.rs",
                'pub fn summary() -> String {\n'
                '    format!("APP_V1|{}|{}|{}", mid_lib::mid_val(), ext_vendor::ext_val(), custom_b_lib::combined())\n'
                '}\n'
                '#[cfg(test)]\nmod tests {\n'
                '    #[test]\n'
                '    fn prints_summary() {\n'
                '        println!("SUMMARY={}", super::summary());\n'
                '    }\n'
                '}\n',
            )
            write_file(
                repo / "engine" / "app" / "src" / "main.rs",
                'fn main() { println!("{}", app::summary()); }\n',
            )

            engine_dir = repo / "engine"
            target_dir = engine_dir / "target"
            archive = tmp_path / "v3_cache.tar"

            # 1. Cold build (tests + bin + git_leaf + git_consumer) + v3 prune
            env = dict(os.environ)
            env["CARGO_INCREMENTAL"] = "0"
            env["CARGO_TERM_COLOR"] = "never"
            env.pop("CARGO_TARGET_DIR", None)
            env.pop("NVF_V3_FLAG", None)
            res = subprocess.run(
                ["cargo", "test", "--workspace", "--all-targets", "--color=never", "--", "--nocapture"],
                cwd=engine_dir,
                env=env,
                capture_output=True,
                text=True,
                encoding="utf-8",
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertIn("SUMMARY=APP_V1|7:SCHEMA_V1:SPEC_V1:DEFAULT:a.wit|11|RS_V1:ALPHA_V1:EXTRA_PRESENT", res.stdout)

            rc = rdc.main(
                [
                    "prune",
                    "--repo-root",
                    str(repo),
                    "--workspaces",
                    "engine -> target",
                    "--cache-workspace-libs",
                ]
            )
            self.assertEqual(rc, 0)

            manifest = json.loads((target_dir / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertEqual(manifest["version"], 3)
            self.assertTrue(manifest["cache_workspace_libs"])
            self.assertEqual(manifest["crates"]["shared_proj"]["kind"], "workspace")
            self.assertEqual(manifest["crates"]["mid_lib"]["kind"], "workspace")
            self.assertIn("schemas/data.txt", manifest["crates"]["mid_lib"]["extra_files"])
            self.assertIn("schemas/wit_dir", manifest["crates"]["mid_lib"]["extra_dirs"])
            # M4: Explicit in-package watched directory (`engine/mid_lib/specs`) is also tracked!
            self.assertIn("engine/mid_lib/specs", manifest["crates"]["mid_lib"]["extra_dirs"])
            self.assertIn("git_leaf", manifest.get("uncacheable", []))
            self.assertIn("git_consumer", manifest.get("uncacheable", []))
            self.assertNotIn("git_leaf", manifest["crates"])
            self.assertNotIn("git_consumer", manifest["crates"])

            # Verify test-* and bin-* hash dirs and git_leaf + git_consumer were pruned!
            for prof in rdc.iter_profile_dirs(target_dir):
                bdir = prof / "build"
                if bdir.is_dir():
                    self.assertFalse((bdir / "git_leaf").exists())
                    self.assertFalse((bdir / "git_consumer").exists())
                    for wpkg in ("app", "mid_lib", "shared_proj"):
                        pdir = bdir / wpkg
                        if pdir.is_dir():
                            for hdir in pdir.iterdir():
                                self.assertTrue(
                                    rdc.is_cacheable_lib_hash_dir(hdir),
                                    f"non-lib hash dir survived pruning: {hdir}",
                                )

            pack_tar(target_dir, archive)

            # 2. Warm leaf edit (`engine/app/src/lib.rs`) on fresh checkout (+120s mtime):
            #    shared_proj, mid_lib, and ALL vendor crates must compile ZERO times!
            shutil.rmtree(target_dir)
            write_file(
                repo / "engine" / "app" / "src" / "lib.rs",
                'pub fn summary() -> String {\n'
                '    format!("APP_V2|{}|{}|{}", mid_lib::mid_val(), ext_vendor::ext_val(), custom_b_lib::combined())\n'
                '}\n'
                '#[cfg(test)]\nmod tests {\n'
                '    #[test]\n'
                '    fn prints_summary() {\n'
                '        println!("SUMMARY={}", super::summary());\n'
                '    }\n'
                '}\n',
            )
            bump_all_source_mtimes(repo, int(time.time()) + 120)
            unpack_tar(archive, engine_dir)
            self.assertEqual(
                rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-workspace-libs",
                    ]
                ),
                0,
            )
            out2, err2 = run_cargo_test(engine_dir, locked=True, package="app")
            self.assertIn("SUMMARY=APP_V2|7:SCHEMA_V1:SPEC_V1:DEFAULT:a.wit|11|RS_V1:ALPHA_V1:EXTRA_PRESENT", out2)
            rebuilt2 = compiled_crates(err2)
            self.assertEqual(rebuilt2, {"app"}, f"expected ONLY app to compile, got {rebuilt2}")

            # 3. H1 regression: Adding a brand-new `.wit` file to `schemas/wit_dir` WITHOUT editing
            #    any existing file must invalidate mid_lib + app while keeping shared_proj & vendors cached!
            shutil.rmtree(target_dir)
            write_file(repo / "schemas" / "wit_dir" / "b.wit", "package c:d;")
            os.utime(repo / "schemas" / "wit_dir" / "b.wit", (1577836800, 1577836800))
            unpack_tar(archive, engine_dir)
            self.assertEqual(
                rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-workspace-libs",
                    ]
                ),
                0,
            )
            out_wit, err_wit = run_cargo_test(engine_dir, locked=True, package="app")
            self.assertIn("SUMMARY=APP_V2|7:SCHEMA_V1:SPEC_V1:DEFAULT:a.wit,b.wit|11|RS_V1:ALPHA_V1:EXTRA_PRESENT", out_wit)
            rebuilt_wit = compiled_crates(err_wit)
            self.assertIn("mid_lib", rebuilt_wit)
            self.assertIn("app", rebuilt_wit)
            self.assertNotIn("shared_proj", rebuilt_wit)
            self.assertNotIn("patched_a", rebuilt_wit)
            (repo / "schemas" / "wit_dir" / "b.wit").unlink()

            # 3b. M4 regression: Adding an EMPTY subdirectory inside an in-package watched dir
            #     (`engine/mid_lib/specs/empty_child`) must invalidate `mid_lib` + `app`!
            shutil.rmtree(target_dir)
            empty_in_pkg = repo / "engine" / "mid_lib" / "specs" / "empty_child"
            empty_in_pkg.mkdir()
            unpack_tar(archive, engine_dir)
            gh_m4 = tmp_path / "gh_m4.txt"
            with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_m4)}):
                self.assertEqual(
                    rdc.main(
                        [
                            "restore",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            "engine -> target",
                            "--cache-workspace-libs",
                        ]
                    ),
                    0,
                )
            self.assertIn("cache-valid=false", gh_m4.read_text(encoding="utf-8"))
            out_m4, err_m4 = run_cargo_test(engine_dir, locked=True, package="app")
            rebuilt_m4 = compiled_crates(err_m4)
            self.assertIn("mid_lib", rebuilt_m4)
            self.assertIn("app", rebuilt_m4)
            self.assertNotIn("shared_proj", rebuilt_m4)
            empty_in_pkg.rmdir()

            # 3c. Maintainer fix #2 regression: deleting an included file (`schemas/data.txt`) OR
            #     a watched directory (`schemas/wit_dir`) must selectively invalidate ONLY `mid_lib`
            #     + `app` (`extra-dep-changed`), NOT discard the whole `target/`!
            data_orig = (repo / "schemas" / "data.txt").read_text(encoding="utf-8")
            shutil.rmtree(target_dir)
            unpack_tar(archive, engine_dir)
            (repo / "schemas" / "data.txt").unlink()
            buf_del_f = io.StringIO()
            with contextlib.redirect_stdout(buf_del_f):
                self.assertEqual(
                    rdc.main(
                        [
                            "restore",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            "engine -> target",
                            "--cache-workspace-libs",
                        ]
                    ),
                    0,
                )
            out_del_f = buf_del_f.getvalue()
            self.assertTrue(target_dir.is_dir(), "deleted extra_file must NOT discard whole target/")
            self.assertIn("mid_lib(extra-dep-changed)", out_del_f)
            self.assertNotIn("removed restored", out_del_f)
            self.assertIn("1 workspace-lib hit(s)", out_del_f)
            write_file(repo / "schemas" / "data.txt", data_orig)

            # Now delete the entire watched directory `schemas/wit_dir`
            wit_a_orig = (repo / "schemas" / "wit_dir" / "a.wit").read_text(encoding="utf-8")
            shutil.rmtree(target_dir)
            unpack_tar(archive, engine_dir)
            shutil.rmtree(repo / "schemas" / "wit_dir")
            buf_del_d = io.StringIO()
            with contextlib.redirect_stdout(buf_del_d):
                self.assertEqual(
                    rdc.main(
                        [
                            "restore",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            "engine -> target",
                            "--cache-workspace-libs",
                        ]
                    ),
                    0,
                )
            out_del_d = buf_del_d.getvalue()
            self.assertTrue(target_dir.is_dir(), "deleted extra_dir must NOT discard whole target/")
            self.assertIn("mid_lib(extra-dep-changed)", out_del_d)
            self.assertNotIn("removed restored", out_del_d)
            self.assertIn("1 workspace-lib hit(s)", out_del_d)
            write_file(repo / "schemas" / "wit_dir" / "a.wit", wit_a_orig)

            # 4. Warm BACKDATED edit to external `schemas/data.txt`:
            #    must invalidate mid_lib + app ONLY, keeping shared_proj + all vendor crates cached!
            shutil.rmtree(target_dir)
            write_file(repo / "schemas" / "data.txt", "SCHEMA_V2")
            os.utime(repo / "schemas" / "data.txt", (1577836800, 1577836800))
            unpack_tar(archive, engine_dir)
            self.assertEqual(
                rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-workspace-libs",
                    ]
                ),
                0,
            )
            out3, err3 = run_cargo_test(engine_dir, locked=True, package="app")
            self.assertIn("SUMMARY=APP_V2|7:SCHEMA_V2:SPEC_V1:DEFAULT:a.wit|11|RS_V1:ALPHA_V1:EXTRA_PRESENT", out3)
            rebuilt3 = compiled_crates(err3)
            self.assertIn("mid_lib", rebuilt3)
            self.assertIn("app", rebuilt3)
            self.assertNotIn("shared_proj", rebuilt3)
            self.assertNotIn("patched_a", rebuilt3)
            self.assertNotIn("patched_b", rebuilt3)

            # 5. Warm env-var change (`NVF_V3_FLAG=OVERRIDE`) with original files:
            #    Cargo must natively detect the env-var change and rebuild mid_lib + app!
            shutil.rmtree(target_dir)
            write_file(repo / "schemas" / "data.txt", "SCHEMA_V1")
            bump_all_source_mtimes(repo, int(time.time()) + 240)
            unpack_tar(archive, engine_dir)
            self.assertEqual(
                rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-workspace-libs",
                    ]
                ),
                0,
            )
            env4 = dict(env)
            env4["NVF_V3_FLAG"] = "OVERRIDE"
            res4 = subprocess.run(
                ["cargo", "test", "-p", "app", "--lib", "--locked", "--color=never", "--", "--nocapture"],
                cwd=engine_dir,
                env=env4,
                capture_output=True,
                text=True,
                encoding="utf-8",
            )
            self.assertEqual(res4.returncode, 0, res4.stderr)
            self.assertIn("SUMMARY=APP_V2|7:SCHEMA_V1:SPEC_V1:OVERRIDE:a.wit|11|RS_V1:ALPHA_V1:EXTRA_PRESENT", res4.stdout)
            rebuilt4 = compiled_crates(res4.stderr)
            self.assertIn("mid_lib", rebuilt4)
            self.assertNotIn("shared_proj", rebuilt4)
            self.assertNotIn("patched_a", rebuilt4)

            # 6. Warm BACKDATED edit to `crates/shared_proj/src/lib.rs`:
            #    must invalidate shared_proj + mid_lib + app while keeping ALL vendor crates cached!
            shutil.rmtree(target_dir)
            write_file(
                repo / "crates" / "shared_proj" / "src" / "lib.rs",
                "pub fn shared_val() -> u32 { 99 + ext_vendor::ext_val() - ext_vendor::ext_val() }\n",
            )
            os.utime(repo / "crates" / "shared_proj" / "src" / "lib.rs", (1577836800, 1577836800))
            unpack_tar(archive, engine_dir)
            self.assertEqual(
                rdc.main(
                    [
                        "restore",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-workspace-libs",
                    ]
                ),
                0,
            )
            out5, err5 = run_cargo_test(engine_dir, locked=True, package="app")
            self.assertIn("SUMMARY=APP_V2|99:SCHEMA_V1:SPEC_V1:DEFAULT:a.wit|11|RS_V1:ALPHA_V1:EXTRA_PRESENT", out5)
            rebuilt5 = compiled_crates(err5)
            self.assertIn("shared_proj", rebuilt5)
            self.assertIn("mid_lib", rebuilt5)
            self.assertIn("app", rebuilt5)
            for v in ("ext_vendor", "patched_a", "patched_b", "sub_one", "sub_two"):
                self.assertNotIn(v, rebuilt5)


class MaintainerReviewV3UnitTests(unittest.TestCase):
    def test_clippy_toml_presence_and_content_rotate_compat_prefix_and_restore_keys(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = make_fixture_repo(root / "repo")
            root_ws = rdc.parse_workspaces(". -> target", repo)
            eng_ws = rdc.parse_workspaces("engine -> target", repo)

            def get_keys(ws_spec: str) -> dict[str, str]:
                gh_out = root / f"keys_{time.time_ns()}.txt"
                with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}):
                    rc = rdc.main(
                        [
                            "keys",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            ws_spec,
                            "--job",
                            "clippy-test",
                            "--cache-workspace-libs",
                        ]
                    )
                self.assertEqual(rc, 0)
                parsed: dict[str, str] = {}
                lines = gh_out.read_text(encoding="utf-8").splitlines()
                i = 0
                while i < len(lines):
                    line = lines[i]
                    if "<<" in line:
                        k, delim = line.split("<<", 1)
                        val_lines = []
                        i += 1
                        while i < len(lines) and lines[i] != delim:
                            val_lines.append(lines[i])
                            i += 1
                        parsed[k] = "\n".join(val_lines)
                    elif "=" in line:
                        k, v = line.split("=", 1)
                        parsed[k] = v
                    i += 1
                return parsed

            base_root_env = rdc.compute_env_hash(root_ws, repo)
            base_eng_env = rdc.compute_env_hash(eng_ws, repo)
            base_eng_keys = get_keys("engine -> target")

            # 1. Adding clippy.toml at repo root rotates env_hash, compat-prefix, AND every restore-key!
            root_clippy = repo / "clippy.toml"
            write_file(root_clippy, "cognitive-complexity-threshold = 15\n")
            env_root_after = rdc.compute_env_hash(root_ws, repo)
            env_eng_after = rdc.compute_env_hash(eng_ws, repo)
            keys_eng_after = get_keys("engine -> target")
            self.assertNotEqual(base_root_env, env_root_after)
            self.assertNotEqual(base_eng_env, env_eng_after)
            self.assertNotEqual(base_eng_keys["compat-prefix"], keys_eng_after["compat-prefix"])
            for rk in keys_eng_after["restore-keys"].splitlines():
                self.assertTrue(
                    rk.startswith(keys_eng_after["compat-prefix"] + "-"),
                    f"restore-key must carry rotated compat-prefix: {rk}",
                )
                self.assertNotIn(base_eng_keys["compat-prefix"], rk)

            # 2. Editing clippy.toml rotates compat-prefix again.
            write_file(root_clippy, "cognitive-complexity-threshold = 10\n")
            env_eng_edit = rdc.compute_env_hash(eng_ws, repo)
            self.assertNotEqual(env_eng_after, env_eng_edit)

            # 3. Removing clippy.toml restores the original baseline env_hash.
            root_clippy.unlink()
            self.assertEqual(rdc.compute_env_hash(eng_ws, repo), base_eng_env)

            # 4. Adding .clippy.toml in engine/ rotates engine's compat-prefix without rotating root's.
            eng_dot_clippy = repo / "engine" / ".clippy.toml"
            write_file(eng_dot_clippy, "too-many-arguments-threshold = 5\n")
            self.assertEqual(rdc.compute_env_hash(root_ws, repo), base_root_env)
            self.assertNotEqual(rdc.compute_env_hash(eng_ws, repo), base_eng_env)
            eng_dot_clippy.unlink()

            # 5. Adding crates/clippy.toml or crates/.clippy.toml (immediate parent of crates/* such as
            #    test=false crates/fnv-extender) rotates BOTH root AND engine compat-prefix + restore-keys!
            for cfg_name in ("clippy.toml", ".clippy.toml"):
                crates_clippy = repo / "crates" / cfg_name
                write_file(crates_clippy, "cognitive-complexity-threshold = 7\n")
                self.assertNotEqual(rdc.compute_env_hash(root_ws, repo), base_root_env)
                self.assertNotEqual(rdc.compute_env_hash(eng_ws, repo), base_eng_env)
                keys_after = get_keys("engine -> target")
                self.assertNotEqual(keys_after["compat-prefix"], base_eng_keys["compat-prefix"])
                for rk in keys_after["restore-keys"].splitlines():
                    self.assertTrue(rk.startswith(keys_after["compat-prefix"] + "-"))
                crates_clippy.unlink()

            # 6. CLIPPY_CONF_DIR rotates env_hash both when set and when its clippy.toml changes.
            conf_dir = root / "clippy_conf"
            conf_dir.mkdir()
            with mock.patch.dict(os.environ, {"CLIPPY_CONF_DIR": str(conf_dir)}):
                env_cdir_empty = rdc.compute_env_hash(eng_ws, repo)
                self.assertNotEqual(env_cdir_empty, base_eng_env)
                write_file(conf_dir / "clippy.toml", "cognitive-complexity-threshold = 12\n")
                env_cdir_v1 = rdc.compute_env_hash(eng_ws, repo)
                self.assertNotEqual(env_cdir_v1, env_cdir_empty)
                write_file(conf_dir / "clippy.toml", "cognitive-complexity-threshold = 4\n")
                env_cdir_v2 = rdc.compute_env_hash(eng_ws, repo)
                self.assertNotEqual(env_cdir_v2, env_cdir_v1)

            # 7. Unreadable clippy.toml rotates compat-prefix safely (:UNSAFE) without crashing cmd_keys.
            write_file(root_clippy, "cognitive-complexity-threshold = 9\n")
            real_read_bytes = Path.read_bytes

            def fail_clippy_read(self_path: Path):
                if self_path.name == "clippy.toml":
                    raise PermissionError("unreadable clippy.toml")
                return real_read_bytes(self_path)

            with mock.patch.object(Path, "read_bytes", fail_clippy_read):
                env_unreadable = rdc.compute_env_hash(eng_ws, repo)
            self.assertNotEqual(env_unreadable, base_eng_env)
            root_clippy.unlink()

    def test_workspace_lib_hash_ignores_docs_and_tracks_cross_workspace_libs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = make_fixture_repo(root / "repo")
            # Add external compile-time inputs referenced by engine/app (include_str! + build.rs dir watch)
            write_file(repo / "schemas" / "data.txt", "SCHEMA_V1\n")
            write_file(repo / "schemas" / "wit_dir" / "a.wit", "world a {}\n")
            app_rs = repo / "engine" / "app" / "src" / "lib.rs"
            write_file(
                app_rs,
                app_rs.read_text(encoding="utf-8")
                + '\nconst _SCHEMA: &str = include_str!("../../../schemas/data.txt");\n',
            )
            write_file(
                repo / "engine" / "app" / "build.rs",
                'fn main() { println!("cargo:rerun-if-changed=../../schemas/wit_dir"); }\n',
            )
            vroots = rdc.parse_vendor_roots("vendor,engine/vendor", repo)
            eng_ws = rdc.parse_workspaces("engine -> target", repo)
            root_ws = rdc.parse_workspaces(". -> target", repo)

            h_eng_1 = rdc.compute_workspace_lib_hash(eng_ws, repo, vroots)
            h_root_1 = rdc.compute_workspace_lib_hash(root_ws, repo, vroots)

            # Editing docs or smoke scenarios outside workspace crates must NOT change either key!
            write_file(repo / "docs" / "readme.md", "updated docs\n")
            self.assertEqual(rdc.compute_workspace_lib_hash(eng_ws, repo, vroots), h_eng_1)
            self.assertEqual(rdc.compute_workspace_lib_hash(root_ws, repo, vroots), h_root_1)

            # Editing an engine crate changes engine's key, NOT root's key!
            orig_app = app_rs.read_text(encoding="utf-8")
            write_file(app_rs, orig_app + "\n// leaf edit\n")
            self.assertNotEqual(rdc.compute_workspace_lib_hash(eng_ws, repo, vroots), h_eng_1)
            self.assertEqual(rdc.compute_workspace_lib_hash(root_ws, repo, vroots), h_root_1)
            write_file(app_rs, orig_app)

            # Editing cross-workspace path dep `crates/shared_proj` rotates BOTH root and engine!
            sp_rs = repo / "crates" / "shared_proj" / "src" / "lib.rs"
            orig_sp = sp_rs.read_text(encoding="utf-8")
            write_file(sp_rs, orig_sp + "\n// shared edit\n")
            self.assertNotEqual(rdc.compute_workspace_lib_hash(eng_ws, repo, vroots), h_eng_1)
            self.assertNotEqual(rdc.compute_workspace_lib_hash(root_ws, repo, vroots), h_root_1)
            write_file(sp_rs, orig_sp)

            # Editing external compile-time inputs referenced by engine libs (`schemas/data.txt`
            # and `schemas/wit_dir/a.wit`) rotates engine's ws_hash (NOT root's!) so schema-only
            # commits do NOT hit an immutable exact cache key!
            data_txt = repo / "schemas" / "data.txt"
            orig_data = data_txt.read_text(encoding="utf-8")
            write_file(data_txt, "SCHEMA_EDITED\n")
            self.assertNotEqual(rdc.compute_workspace_lib_hash(eng_ws, repo, vroots), h_eng_1)
            self.assertEqual(rdc.compute_workspace_lib_hash(root_ws, repo, vroots), h_root_1)
            write_file(data_txt, orig_data)

            wit_a = repo / "schemas" / "wit_dir" / "a.wit"
            orig_wit = wit_a.read_text(encoding="utf-8")
            write_file(wit_a, orig_wit + "\n// wit edit\n")
            self.assertNotEqual(rdc.compute_workspace_lib_hash(eng_ws, repo, vroots), h_eng_1)
            self.assertEqual(rdc.compute_workspace_lib_hash(root_ws, repo, vroots), h_root_1)
            write_file(wit_a, orig_wit)

            # package.build = false must NOT treat an existing build.rs as a cacheable build script.
            no_build_dir = root / "no_build_crate"
            write_file(no_build_dir / "build.rs", "fn main() {}\n")
            self.assertFalse(
                rdc._pkg_has_cacheable_lib_or_build(None, no_build_dir, {"package": {"build": False}})
            )

    def test_restore_save_recommended_time_cadence_and_force_reasons(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            base_now = 1_750_000_000

            # Create 3 workspace crates + 1 vendor crate:
            # lib_a (unchanged), lib_b (changed), lib_c (depends on lib_b), ven_x (vendor).
            pkgs = {}
            for name in ("lib_a", "lib_b", "lib_c"):
                pdir = repo / "engine" / name
                write_file(pdir / "Cargo.toml", f'[package]\nname = "{name}"\nversion = "0.1.0"\n')
                write_file(pdir / "src" / "lib.rs", f"pub fn {name}() -> u32 {{ 1 }}\n")
                pkgs[name] = {
                    "id": f"id-{name}",
                    "name": name,
                    "targets": [{"name": name, "kind": ["lib"]}],
                    "manifest_path": str(pdir / "Cargo.toml"),
                }
            ven_dir = repo / "vendor" / "ven_x"
            write_file(ven_dir / "Cargo.toml", '[package]\nname = "ven_x"\nversion = "0.1.0"\n')
            write_file(ven_dir / "src" / "lib.rs", "pub fn ven_x() -> u32 { 1 }\n")
            ven_pkg = {
                "id": "id-ven_x",
                "name": "ven_x",
                "targets": [{"name": "ven_x", "kind": ["lib"]}],
                "manifest_path": str(ven_dir / "Cargo.toml"),
                "_vendor_dir": ven_dir,
                "_vendor_rel": "vendor/ven_x",
            }

            fake_info = {
                "external": [],
                "vendor": [ven_pkg],
                "project": [pkgs["lib_a"], pkgs["lib_b"], pkgs["lib_c"]],
                "rev_deps": {"id-lib_b": {"id-lib_c"}},
                "pkg_by_id": {**{p["id"]: p for p in pkgs.values()}, "id-ven_x": ven_pkg},
            }

            def setup_cached_target(
                dep_h: str = "dep111",
                ven_h: str = "ven222",
                saved_at: Any = base_now - 3600,
                include_saved_at: bool = True,
                tgt: Path | None = None,
            ) -> None:
                tdir = tgt or target
                if tdir.exists():
                    shutil.rmtree(tdir)
                crates_map = {}
                write_file(tdir / "release" / "deps" / "libven_x-1111111111111111.rlib", "rlib-ven_x")
                write_file(
                    tdir / "release" / ".fingerprint" / "ven_x-1111111111111111" / "lib-ven_x",
                    "fp",
                )
                crates_map["ven_x"] = {
                    "kind": "vendor",
                    "rel_dir": "vendor/ven_x",
                    "sha256": rdc.hash_directory_tree(ven_dir),
                    "artifacts_sha256": rdc.hash_pkg_artifacts(tdir, ven_pkg),
                    "mtime_sec": 1_700_000_000,
                }
                for name, pkg in pkgs.items():
                    pdir = repo / "engine" / name
                    write_file(tdir / "release" / "deps" / f"lib{name}-1111111111111111.rlib", f"rlib-{name}")
                    write_file(
                        tdir / "release" / ".fingerprint" / f"{name}-1111111111111111" / f"lib-{name}",
                        "fp",
                    )
                    crates_map[name] = {
                        "kind": "workspace",
                        "rel_dir": f"engine/{name}",
                        "sha256": rdc.hash_directory_tree(pdir),
                        "artifacts_sha256": rdc.hash_pkg_artifacts(tdir, pkg),
                        "mtime_sec": 1_700_000_000,
                        "extra_files": {},
                        "extra_dirs": {},
                        "absent_paths": [],
                    }
                doc: dict[str, Any] = {
                    "version": rdc.MANIFEST_VERSION,
                    "cache_workspace_libs": True,
                    "dep_hash": dep_h,
                    "vendor_hash": ven_h,
                    "crates": crates_map,
                    "unbuilt": [],
                    "uncacheable": [],
                }
                if include_saved_at:
                    doc["saved_at"] = saved_at
                write_file(tdir / rdc.MANIFEST_NAME, json.dumps(doc))

            def run_restore_case(
                dep_h: str = "dep111",
                ven_h: str = "ven222",
                interval_hours: str = "12",
                cache_hit: str = "false",
                now_ts: int = base_now,
                cache_ws_libs: bool = True,
                workspaces: str = "engine -> target",
            ):
                gh_out = root / f"out_{time.time_ns()}.txt"
                gh_env = root / f"env_{time.time_ns()}.txt"
                buf = io.StringIO()
                argv = [
                    "restore",
                    "--repo-root",
                    str(repo),
                    "--workspaces",
                    workspaces,
                    "--cache-hit",
                    cache_hit,
                    "--key",
                    "v3-dep-test-key",
                    "--dep-hash",
                    dep_h,
                    "--vendor-hash",
                    ven_h,
                    "--min-save-interval-hours",
                    interval_hours,
                ]
                if cache_ws_libs:
                    argv.append("--cache-workspace-libs")
                with (
                    mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out), "GITHUB_ENV": str(gh_env)}),
                    mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                    mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                    mock.patch.object(rdc.time, "time", return_value=float(now_ts)),
                    contextlib.redirect_stdout(buf),
                ):
                    rc = rdc.main(argv)
                self.assertEqual(rc, 0)
                return gh_out.read_text(encoding="utf-8"), gh_env.read_text(encoding="utf-8"), buf.getvalue()

            # 1. Within 12h interval (age = 1h), even when ALL 3 workspace libs are invalidated -> save-recommended=false!
            setup_cached_target(saved_at=base_now - 3600)
            for name in ("lib_a", "lib_b"):
                write_file(repo / "engine" / name / "src" / "lib.rs", f"pub fn {name}() -> u32 {{ 2 }}\n")
            out1, env1, log1 = run_restore_case()
            self.assertIn("save-recommended=false", out1)
            self.assertIn("NVF_DEP_CACHE_SAVE_RECOMMENDED=false", env1)
            self.assertIn("NVF_DEP_CACHE_SAVE_RECOMMENDED_KEY=v3-dep-test-key", env1)
            self.assertIn("3 workspace lib(s) invalidated", log1)
            for name in ("lib_a", "lib_b"):
                write_file(repo / "engine" / name / "src" / "lib.rs", f"pub fn {name}() -> u32 {{ 1 }}\n")

            # 2. Boundary: 11h 59m 59s -> false; exact 12h 0m 0s -> true (even when only 1 leaf lib changed)!
            setup_cached_target(saved_at=base_now - (12 * 3600 - 1))
            write_file(repo / "engine" / "lib_a" / "src" / "lib.rs", "pub fn lib_a() -> u32 { 3 }\n")
            out2a, _, _ = run_restore_case()
            self.assertIn("save-recommended=false", out2a)
            write_file(repo / "engine" / "lib_a" / "src" / "lib.rs", "pub fn lib_a() -> u32 { 1 }\n")

            setup_cached_target(saved_at=base_now - 12 * 3600)
            write_file(repo / "engine" / "lib_a" / "src" / "lib.rs", "pub fn lib_a() -> u32 { 3 }\n")
            out2b, env2b, log2b = run_restore_case()
            self.assertIn("save-recommended=true", out2b)
            self.assertIn("NVF_DEP_CACHE_SAVE_RECOMMENDED=true", env2b)
            self.assertIn("cache-age(12.0h>=12h)", log2b)
            write_file(repo / "engine" / "lib_a" / "src" / "lib.rs", "pub fn lib_a() -> u32 { 1 }\n")

            # 3. Exact cache hit -> save-recommended=false ALWAYS, even when 48h old or interval=0!
            setup_cached_target(saved_at=base_now - 48 * 3600)
            out3a, _, _ = run_restore_case(cache_hit="true")
            self.assertIn("save-recommended=false", out3a)
            out3b, _, _ = run_restore_case(interval_hours="0", cache_hit="true")
            self.assertIn("save-recommended=false", out3b)

            # 4. dep_hash / vendor_hash changed at age=5m -> save-recommended=true immediately!
            setup_cached_target(dep_h="dep_old", ven_h="ven222", saved_at=base_now - 300)
            out4a, _, log4a = run_restore_case(dep_h="dep_new", ven_h="ven222")
            self.assertIn("save-recommended=true", out4a)
            self.assertIn("dep-hash-changed", log4a)

            setup_cached_target(dep_h="dep111", ven_h="ven_old", saved_at=base_now - 300)
            out4b, _, log4b = run_restore_case(dep_h="dep111", ven_h="ven_new")
            self.assertIn("save-recommended=true", out4b)
            self.assertIn("vendor-hash-changed", log4b)

            # 5. Vendor crate invalidated at age=5m -> save-recommended=true immediately!
            setup_cached_target(saved_at=base_now - 300)
            write_file(ven_dir / "src" / "lib.rs", "pub fn ven_x() -> u32 { 99 }\n")
            out5, _, log5 = run_restore_case()
            self.assertIn("save-recommended=true", out5)
            self.assertIn("vendor-invalidated", log5)
            write_file(ven_dir / "src" / "lib.rs", "pub fn ven_x() -> u32 { 1 }\n")

            # 6. Cold target, missing manifest, and mode mismatch -> save-recommended=true!
            shutil.rmtree(target)
            out6a, _, log6a = run_restore_case()
            self.assertIn("save-recommended=true", out6a)
            self.assertIn("cold-target", log6a)

            setup_cached_target(saved_at=base_now - 300)
            (target / rdc.MANIFEST_NAME).unlink()
            out6b, _, log6b = run_restore_case()
            self.assertIn("save-recommended=true", out6b)
            self.assertIn("missing-manifest", log6b)

            setup_cached_target(saved_at=base_now - 300)
            mdoc = json.loads((target / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            mdoc["cache_workspace_libs"] = False
            write_file(target / rdc.MANIFEST_NAME, json.dumps(mdoc))
            out6c, _, log6c = run_restore_case()
            self.assertIn("save-recommended=true", out6c)
            self.assertIn("mode-mismatch", log6c)

            # 7. Missing or invalid saved_at -> save-recommended=true (missing-saved-at)!
            for bad_val, inc in ((None, False), (None, True), (0, True), (-10, True), (True, True), ("bad", True)):
                setup_cached_target(saved_at=bad_val, include_saved_at=inc)
                out7, _, log7 = run_restore_case()
                self.assertIn("save-recommended=true", out7)
                self.assertIn("missing-saved-at", log7)

            # 8. Clock skew: future > 5m -> save-recommended=true (clock-skew); minor -60s NTP drift -> false!
            setup_cached_target(saved_at=base_now + 600)
            out8a, _, log8a = run_restore_case()
            self.assertIn("save-recommended=true", out8a)
            self.assertIn("clock-skew", log8a)

            setup_cached_target(saved_at=base_now + 60)
            out8b, _, _ = run_restore_case()
            self.assertIn("save-recommended=false", out8b)

            # 9. --min-save-interval-hours 0 refreshes immediately even at age=0 or minor NTP skew -5s!
            for ts_off in (0, 5):
                setup_cached_target(saved_at=base_now + ts_off)
                out9, _, log9 = run_restore_case(interval_hours="0")
                self.assertIn("save-recommended=true", out9)
                self.assertIn("save-interval-0h", log9)

            # 10. Empty interval defaults to 12h; negative/NaN/inf/non-numeric intervals are rejected.
            self.assertEqual(rdc._parse_min_save_interval_hours(""), 12.0)
            self.assertEqual(rdc._parse_min_save_interval_hours(None), 12.0)
            for bad_interval in ("-1", "nan", "inf", "-inf", "abc", True):
                with self.assertRaises(rdc.argparse.ArgumentTypeError):
                    rdc._parse_min_save_interval_hours(bad_interval)

            # 11. Dual-workspace (windows-clippy style): if EITHER workspace is >= 12h old -> save-recommended=true!
            root_target = repo / "target"
            setup_cached_target(saved_at=base_now - 3600, tgt=root_target)
            setup_cached_target(saved_at=base_now - 13 * 3600, tgt=target)
            out11, _, log11 = run_restore_case(workspaces=". -> target\nengine -> target")
            self.assertIn("save-recommended=true", out11)
            self.assertIn("cache-age(13.0h>=12h)", log11)
            shutil.rmtree(root_target)

            # 12. Vendor-only mode (no --cache-workspace-libs) preserves V2 save-recommended=true on cache miss.
            setup_cached_target(saved_at=base_now - 300)
            mdoc_v = json.loads((target / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            mdoc_v["cache_workspace_libs"] = False
            mdoc_v["crates"] = {"ven_x": mdoc_v["crates"]["ven_x"]}
            write_file(target / rdc.MANIFEST_NAME, json.dumps(mdoc_v))
            for name in ("lib_a", "lib_b", "lib_c"):
                (target / "release" / "deps" / f"lib{name}-1111111111111111.rlib").unlink()
                shutil.rmtree(target / "release" / ".fingerprint" / f"{name}-1111111111111111")
            out12, _, _ = run_restore_case(cache_ws_libs=False)
            self.assertIn("save-recommended=true", out12)

            # 13. Full cmd_prune -> cmd_restore round-trip records saved_at, dep_hash, vendor_hash!
            setup_cached_target(dep_h="old", ven_h="old", saved_at=base_now - 99999)
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                mock.patch.object(rdc.time, "time", return_value=float(base_now)),
            ):
                rc_p = rdc.main(
                    [
                        "prune",
                        "--repo-root",
                        str(repo),
                        "--workspaces",
                        "engine -> target",
                        "--cache-workspace-libs",
                        "--dep-hash",
                        "dep_rt_999",
                        "--vendor-hash",
                        "ven_rt_888",
                    ]
                )
            self.assertEqual(rc_p, 0)
            saved_manifest = json.loads((target / rdc.MANIFEST_NAME).read_text(encoding="utf-8"))
            self.assertEqual(saved_manifest.get("dep_hash"), "dep_rt_999")
            self.assertEqual(saved_manifest.get("vendor_hash"), "ven_rt_888")
            self.assertEqual(saved_manifest.get("saved_at"), base_now)

            # 1h after prune -> save-recommended=false; 12h after prune -> save-recommended=true!
            out13a, _, _ = run_restore_case("dep_rt_999", "ven_rt_888", now_ts=base_now + 3600)
            self.assertIn("save-recommended=false", out13a)
            out13b, _, _ = run_restore_case("dep_rt_999", "ven_rt_888", now_ts=base_now + 12 * 3600)
            self.assertIn("save-recommended=true", out13b)

    def test_save_action_if_conditions_truth_table(self):
        """Parse the actual composite action YAML files and verify every save-decision path."""
        restore_yml = (ROOT / ".github" / "actions" / "rust-dep-cache-restore" / "action.yml").read_text(
            encoding="utf-8"
        )
        save_yml = (ROOT / ".github" / "actions" / "rust-dep-cache-save" / "action.yml").read_text(
            encoding="utf-8"
        )

        # Verify restore action exposes min-save-interval-hours (default 12) and passes it to restore.
        self.assertIn("min-save-interval-hours:", restore_yml)
        self.assertIn('default: "12"', restore_yml)
        self.assertIn("NVF_MIN_SAVE_INTERVAL_HOURS: ${{ inputs.min-save-interval-hours }}", restore_yml)
        self.assertIn('--min-save-interval-hours "$NVF_MIN_SAVE_INTERVAL_HOURS"', restore_yml)

        # Extract the exact `if:` expressions from rust-dep-cache-save/action.yml.
        if_exprs = [
            m.group(1).strip()
            for m in re.finditer(r"^\s+if:\s*(.+)$", save_yml, flags=re.MULTILINE)
        ]
        self.assertEqual(len(if_exprs), 3, f"expected 3 guarded steps in save action, got {if_exprs}")
        skip_expr, prune_expr, save_expr = if_exprs

        # Faithful recursive-descent evaluator for GitHub Actions boolean expressions:
        # precedence: parentheses > (==, !=) > && > ||
        token_re = re.compile(r"\s*(&&|\|\||==|!=|\(|\)|'[^']*'|[A-Za-z0-9_.-]+)")

        def eval_gha_expr(expr: str, ctx: dict[str, str]) -> bool:
            tokens = token_re.findall(expr)
            rebuilt = "".join(tokens)
            self.assertEqual(
                rebuilt,
                re.sub(r"\s+", "", expr),
                f"unparsed tokens in GHA expression: {expr}",
            )
            pos = 0

            def peek() -> str | None:
                return tokens[pos] if pos < len(tokens) else None

            def consume() -> str:
                nonlocal pos
                tok = tokens[pos]
                pos += 1
                return tok

            def parse_or() -> bool:
                val = parse_and()
                while peek() == "||":
                    consume()
                    rhs = parse_and()
                    val = val or rhs
                return val

            def parse_and() -> bool:
                val = parse_atom()
                while peek() == "&&":
                    consume()
                    rhs = parse_atom()
                    val = val and rhs
                return val

            def parse_val() -> str:
                tok = consume()
                if tok.startswith("'") and tok.endswith("'"):
                    return tok[1:-1]
                self.assertIn(tok, ctx, f"unexpected context reference {tok!r} in {expr}")
                return ctx[tok]

            def parse_atom() -> bool:
                if peek() == "(":
                    consume()
                    val = parse_or()
                    self.assertEqual(consume(), ")")
                    return val
                lhs = parse_val()
                op = consume()
                rhs = parse_val()
                if op == "==":
                    return lhs == rhs
                if op == "!=":
                    return lhs != rhs
                raise AssertionError(f"unexpected operator {op!r} in {expr}")

            res = parse_or()
            self.assertEqual(pos, len(tokens), f"trailing tokens in {expr}")
            return res

        # Exhaustive truth table across ALL 486 combinations!
        tested = 0
        for save_if in ("true", "false"):
            for cache_hit in ("true", "false", ""):
                for save_rec_in in ("auto", "true", "false"):
                    for env_key in ("k-cur", "k-other", ""):
                        for env_rec in ("true", "false", ""):
                            for prune_out in ("true", "false", ""):
                                ctx = {
                                    "inputs.save-if": save_if,
                                    "inputs.cache-hit": cache_hit,
                                    "inputs.save-recommended": save_rec_in,
                                    "inputs.key": "k-cur",
                                    "env.NVF_DEP_CACHE_SAVE_RECOMMENDED_KEY": env_key,
                                    "env.NVF_DEP_CACHE_SAVE_RECOMMENDED": env_rec,
                                    "steps.prune.outputs.cacheable": prune_out,
                                }
                                did_skip = eval_gha_expr(skip_expr, ctx)
                                did_prune = eval_gha_expr(prune_expr, ctx)
                                # In GitHub Actions, a skipped step has empty outputs ('').
                                save_ctx = dict(ctx)
                                if not did_prune:
                                    save_ctx["steps.prune.outputs.cacheable"] = ""
                                did_save = eval_gha_expr(save_expr, save_ctx)

                                # 1. Skip and Prune are strictly mutually exclusive.
                                self.assertFalse(did_skip and did_prune, f"both skip and prune ran: {ctx}")

                                # 2. Eligible iff save-if == 'true' and cache-hit != 'true'.
                                eligible = save_if == "true" and cache_hit != "true"
                                if not eligible:
                                    self.assertFalse(did_skip, f"skip ran when ineligible: {ctx}")
                                    self.assertFalse(did_prune, f"prune ran when ineligible: {ctx}")
                                    self.assertFalse(did_save, f"save ran when ineligible: {ctx}")
                                else:
                                    # Exact partition: either skip or prune runs.
                                    self.assertTrue(did_skip ^ did_prune, f"neither skip nor prune ran: {ctx}")
                                    expect_skip = save_rec_in == "false" or (
                                        save_rec_in != "true"
                                        and env_key == "k-cur"
                                        and env_rec == "false"
                                    )
                                    self.assertEqual(did_skip, expect_skip, f"wrong skip decision: {ctx}")
                                    self.assertEqual(did_prune, not expect_skip, f"wrong prune decision: {ctx}")
                                    self.assertEqual(
                                        did_save,
                                        did_prune and prune_out == "true",
                                        f"wrong save decision: {ctx}",
                                    )
                                tested += 1
        self.assertEqual(tested, 486)

    def test_24h_multi_merge_save_cadence_simulation(self):
        """Simulate rapid main merges touching hubs (fnv-esm-like) and leaf crates over 25h."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"

            # Build a 10-crate synthetic graph: hub -> mid_1..mid_7 -> leaf_a, leaf_b.
            # Editing `hub` invalidates 10/10 crates; editing `leaf_a` invalidates 1/10 crates.
            names = ["hub"] + [f"mid_{i}" for i in range(1, 8)] + ["leaf_a", "leaf_b"]
            pkgs = {}
            for name in names:
                pdir = repo / "engine" / name
                write_file(pdir / "Cargo.toml", f'[package]\nname = "{name}"\nversion = "0.1.0"\n')
                write_file(pdir / "src" / "lib.rs", f"pub fn {name}() -> u32 {{ 0 }}\n")
                pkgs[name] = {
                    "id": f"id-{name}",
                    "name": name,
                    "targets": [{"name": name, "kind": ["lib"]}],
                    "manifest_path": str(pdir / "Cargo.toml"),
                }
            rev_deps: dict[str, set[str]] = {
                "id-hub": {f"id-mid_{i}" for i in range(1, 8)},
                "id-mid_1": {"id-leaf_a", "id-leaf_b"},
            }
            fake_info = {
                "external": [],
                "vendor": [],
                "project": list(pkgs.values()),
                "rev_deps": rev_deps,
                "pkg_by_id": {p["id"]: p for p in pkgs.values()},
            }

            def populate_built_artifacts() -> None:
                for name in names:
                    write_file(target / "release" / "deps" / f"lib{name}-1111111111111111.rlib", f"rlib-{name}")
                    write_file(
                        target / "release" / ".fingerprint" / f"{name}-1111111111111111" / f"lib-{name}",
                        "fp",
                    )

            def parse_gh_outputs(p: Path) -> dict[str, str]:
                return dict(line.split("=", 1) for line in p.read_text(encoding="utf-8").splitlines() if "=" in line)

            t0 = 1_760_000_000
            # (hour_offset, crate_edited, dep_hash, expect_save)
            merges = [
                (0.0, None, "dep_v1", True),       # Cold initial save
                (1.0, "hub", "dep_v1", False),     # All 10 crates invalidated, age=1h < 12h -> SKIP save
                (3.0, "hub", "dep_v1", False),     # Hub again, age=3h < 12h -> SKIP save
                (6.0, "leaf_a", "dep_v1", False),  # Leaf crate, age=6h < 12h -> SKIP save
                (11.5, "hub", "dep_v1", False),    # Still under 12h -> SKIP save
                (12.0, "leaf_b", "dep_v1", True),  # 12h elapsed: leaf_b edit triggers refresh save!
                (14.0, "hub", "dep_v1", False),    # Age reset to 2h -> SKIP save
                (16.0, "leaf_a", "dep_v2", True),  # Cargo.lock changed -> immediate save despite age=4h!
                (20.0, "hub", "dep_v2", False),    # Age=4h since dep_v2 save -> SKIP save
                (28.0, "leaf_a", "dep_v2", True),  # 12h since dep_v2 save -> scheduled refresh save!
            ]

            saved_snapshot: Path | None = None
            saves_executed = 0

            for idx, (hr, edited_crate, dep_h, expect_save) in enumerate(merges):
                now_ts = int(t0 + hr * 3600)
                if edited_crate is not None:
                    write_file(
                        repo / "engine" / edited_crate / "src" / "lib.rs",
                        f"pub fn {edited_crate}() -> u32 {{ {idx + 1} }}\n",
                    )

                # Simulate fresh CI runner restoring last saved target (if any).
                if target.exists():
                    shutil.rmtree(target)
                if saved_snapshot is not None:
                    shutil.copytree(saved_snapshot, target)

                gh_out = root / f"sim_out_{idx}.txt"
                with (
                    mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(gh_out)}),
                    mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                    mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                    mock.patch.object(rdc.time, "time", return_value=float(now_ts)),
                    contextlib.redirect_stdout(io.StringIO()),
                ):
                    rc = rdc.main(
                        [
                            "restore",
                            "--repo-root",
                            str(repo),
                            "--workspaces",
                            "engine -> target",
                            "--cache-workspace-libs",
                            "--cache-hit",
                            "false",
                            "--key",
                            f"v3-dep-sim-{idx}",
                            "--dep-hash",
                            dep_h,
                            "--vendor-hash",
                            "ven_v1",
                            "--min-save-interval-hours",
                            "12",
                        ]
                    )
                self.assertEqual(rc, 0)
                outs = parse_gh_outputs(gh_out)
                save_rec = outs["save-recommended"] == "true"
                self.assertEqual(
                    save_rec,
                    expect_save,
                    f"merge #{idx} at t={hr}h ({edited_crate}, {dep_h}): expected save={expect_save}, got {outs}",
                )

                # Cargo rebuilds any missing/invalidated crates.
                populate_built_artifacts()

                if save_rec:
                    saves_executed += 1
                    with (
                        mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                        mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                        mock.patch.object(rdc.time, "time", return_value=float(now_ts)),
                        contextlib.redirect_stdout(io.StringIO()),
                    ):
                        rc_p = rdc.main(
                            [
                                "prune",
                                "--repo-root",
                                str(repo),
                                "--workspaces",
                                "engine -> target",
                                "--cache-workspace-libs",
                                "--dep-hash",
                                dep_h,
                                "--vendor-hash",
                                "ven_v1",
                            ]
                        )
                    self.assertEqual(rc_p, 0)
                    snap = root / f"snap_{idx}"
                    shutil.copytree(target, snap)
                    saved_snapshot = snap

            self.assertEqual(saves_executed, 4)

    def test_deleted_extra_file_and_watched_dir_do_not_discard_target(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            target = repo / "engine" / "target"
            extra_f = repo / "schemas" / "spec.wit"
            extra_d = repo / "schemas" / "wit_dir"
            write_file(extra_f, "package test:a;\n")
            write_file(extra_d / "x.wit", "world x {}\n")
            f_sha = rdc.hash_regular_file(extra_f)
            d_sha = rdc.hash_watched_directory_tree(extra_d)

            keep_dir = repo / "engine" / "keep_lib"
            wit_dir = repo / "engine" / "wit_lib"
            write_file(keep_dir / "Cargo.toml", '[package]\nname = "keep_lib"\nversion = "0.1.0"\n')
            write_file(wit_dir / "Cargo.toml", '[package]\nname = "wit_lib"\nversion = "0.1.0"\n')
            keep_pkg = {"id": "id-keep", "name": "keep_lib", "targets": [{"name": "keep_lib", "kind": ["lib"]}], "manifest_path": str(keep_dir / "Cargo.toml")}
            wit_pkg = {"id": "id-wit", "name": "wit_lib", "targets": [{"name": "wit_lib", "kind": ["lib"]}], "manifest_path": str(wit_dir / "Cargo.toml")}
            fake_info = {
                "external": [],
                "vendor": [],
                "project": [keep_pkg, wit_pkg],
                "rev_deps": {},
                "pkg_by_id": {"id-keep": keep_pkg, "id-wit": wit_pkg},
            }

            def seed_target():
                if target.exists():
                    shutil.rmtree(target)
                for pkg in (keep_pkg, wit_pkg):
                    n = pkg["name"]
                    write_file(target / "release" / "deps" / f"lib{n}-1111111111111111.rlib", f"rlib-{n}")
                    write_file(target / "release" / ".fingerprint" / f"{n}-1111111111111111" / f"lib-{n}", "fp")
                write_file(
                    target / rdc.MANIFEST_NAME,
                    json.dumps(
                        {
                            "version": rdc.MANIFEST_VERSION,
                            "cache_workspace_libs": True,
                            "crates": {
                                "keep_lib": {
                                    "kind": "workspace",
                                    "rel_dir": "engine/keep_lib",
                                    "sha256": rdc.hash_directory_tree(keep_dir),
                                    "artifacts_sha256": rdc.hash_pkg_artifacts(target, keep_pkg),
                                    "mtime_sec": 1_700_000_000,
                                    "extra_files": {},
                                    "extra_dirs": {},
                                    "absent_paths": [],
                                },
                                "wit_lib": {
                                    "kind": "workspace",
                                    "rel_dir": "engine/wit_lib",
                                    "sha256": rdc.hash_directory_tree(wit_dir),
                                    "artifacts_sha256": rdc.hash_pkg_artifacts(target, wit_pkg),
                                    "mtime_sec": 1_700_000_000,
                                    "extra_files": {"schemas/spec.wit": f_sha},
                                    "extra_dirs": {"schemas/wit_dir": d_sha},
                                    "absent_paths": [],
                                },
                            },
                            "unbuilt": [],
                            "uncacheable": [],
                        }
                    ),
                )

            # Case 1: Delete included file `schemas/spec.wit`
            seed_target()
            extra_f.unlink()
            buf1 = io.StringIO()
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                contextlib.redirect_stdout(buf1),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"])
            self.assertEqual(rc, 0)
            self.assertTrue((target / "release" / "deps" / "libkeep_lib-1111111111111111.rlib").is_file())
            self.assertFalse((target / "release" / "deps" / "libwit_lib-1111111111111111.rlib").exists())
            self.assertIn("wit_lib(extra-dep-changed)", buf1.getvalue())
            self.assertNotIn("removed restored", buf1.getvalue())

            # Case 2: Restore file, delete watched directory `schemas/wit_dir`
            write_file(extra_f, "package test:a;\n")
            seed_target()
            shutil.rmtree(extra_d)
            buf2 = io.StringIO()
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                contextlib.redirect_stdout(buf2),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"])
            self.assertEqual(rc, 0)
            self.assertTrue((target / "release" / "deps" / "libkeep_lib-1111111111111111.rlib").is_file())
            self.assertFalse((target / "release" / "deps" / "libwit_lib-1111111111111111.rlib").exists())
            self.assertIn("wit_lib(extra-dep-changed)", buf2.getvalue())
            self.assertNotIn("removed restored", buf2.getvalue())

            # Case 3: Replace included file with a directory AND watched dir with a regular file ->
            # must selectively invalidate wit_lib(extra-dep-changed), NOT discard whole target/!
            extra_f.unlink()
            extra_f.mkdir(parents=True)
            write_file(extra_f / "inner.wit", "inner")
            write_file(extra_d, "now a regular file")
            seed_target()
            buf3 = io.StringIO()
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                contextlib.redirect_stdout(buf3),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"])
            self.assertEqual(rc, 0)
            self.assertTrue((target / "release" / "deps" / "libkeep_lib-1111111111111111.rlib").is_file())
            self.assertFalse((target / "release" / "deps" / "libwit_lib-1111111111111111.rlib").exists())
            self.assertIn("wit_lib(extra-dep-changed)", buf3.getvalue())
            self.assertNotIn("removed restored", buf3.getvalue())

            # Case 4: Delete entire parent directory `schemas/` -> selective invalidation, keep target/.
            shutil.rmtree(repo / "schemas")
            seed_target()
            buf4 = io.StringIO()
            with (
                mock.patch.object(rdc, "classify_workspace", return_value=fake_info),
                mock.patch.object(rdc, "collect_pkg_external_deps", return_value=({}, {}, [])),
                contextlib.redirect_stdout(buf4),
            ):
                rc = rdc.main(["restore", "--repo-root", str(repo), "--workspaces", "engine -> target", "--cache-workspace-libs"])
            self.assertEqual(rc, 0)
            self.assertTrue((target / "release" / "deps" / "libkeep_lib-1111111111111111.rlib").is_file())
            self.assertFalse((target / "release" / "deps" / "libwit_lib-1111111111111111.rlib").exists())
            self.assertIn("wit_lib(extra-dep-changed)", buf4.getvalue())
            self.assertNotIn("removed restored", buf4.getvalue())


if __name__ == "__main__":
    unittest.main()
