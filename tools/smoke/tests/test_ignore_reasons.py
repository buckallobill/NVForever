"""Every ignored Rust test says why (#7904): `#[ignore = "reason"]`, never a bare
`#[ignore]`, so whoever reads a test run's "ignored" count can tell what each one waits
for (game data, a fixture built by hand, a live service, a parent test that runs it in a
process of its own) without opening the code. The same for `cfg_attr(..., ignore)`."""

import re
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]

# A bare ignore attribute: `#[ignore]`, or `ignore` with no `= "..."` as the last
# argument of a `cfg_attr`. A doc comment that mentions `#[ignore]` is not code.
BARE = re.compile(r"#\[\s*ignore\s*\]|#\[\s*cfg_attr\s*\(.*,\s*ignore\s*\)\s*\]")
SKIP = {"target", ".git", "node_modules"}
# Verbatim third-party vendored trees at the two repository vendor roots only.
VENDOR_PREFIXES = (("vendor",), ("engine", "vendor"))


def rust_files(root: Path):
    for path in root.rglob("*.rs"):
        parts = path.relative_to(root).parts
        if SKIP.isdisjoint(parts) and not any(parts[: len(p)] == p for p in VENDOR_PREFIXES):
            yield path


def bare_ignores(text: str) -> list[int]:
    """The line numbers (from 1) of the bare ignore attributes in a Rust file."""
    out = []
    for n, line in enumerate(text.splitlines(), 1):
        code = line.split("//", 1)[0]
        if BARE.search(code):
            out.append(n)
    return out


class IgnoreReasons(unittest.TestCase):
    def test_every_ignored_test_gives_a_reason(self):
        found = []
        for path in rust_files(ROOT):
            for n in bare_ignores(path.read_text(encoding="utf-8", errors="replace")):
                found.append(f"{path.relative_to(ROOT).as_posix()}:{n}")
        self.assertEqual(found, [], "give these a reason: #[ignore = \"why\"]")

    def test_the_reader(self):
        text = (
            "#[test]\n#[ignore]\nfn a() {}\n"
            "#[ignore = \"needs NVF_DATA\"]\nfn b() {}\n"
            "    #[ignore ]\n"
            "// kept `#[ignore]`d until #1459\n"
            "#[cfg_attr(windows, ignore)]\n"
            "#[cfg_attr(windows, ignore = \"opens a TCP listener\")]\n"
        )
        self.assertEqual(bare_ignores(text), [2, 6, 8])

    def test_skips_vendor_trees_but_checks_workspace_crates(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for rel in (
                "crates/example/src/lib.rs",
                "crates/example/src/vendor/mod.rs",
                "vendor/dep/src/lib.rs",
                "engine/vendor/dep/src/lib.rs",
            ):
                p = root / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("#[test]\n#[ignore]\nfn t() {}\n", encoding="utf-8")
            seen = sorted(p.relative_to(root).as_posix() for p in rust_files(root))
            self.assertEqual(seen, ["crates/example/src/lib.rs", "crates/example/src/vendor/mod.rs"])


if __name__ == "__main__":
    unittest.main()
