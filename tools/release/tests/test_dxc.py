"""Tests for tools/release/dxc.py (#10259): the pin, the artifact, the fetch and the staging
of dxcompiler.dll into a package, and the workflows that use them."""

import contextlib
import hashlib
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools" / "release"))

import dxc  # noqa: E402

DLL_BYTES = b"MZ made-up dll for the tests"
DIGEST = hashlib.sha256(DLL_BYTES).hexdigest()
COMMIT = "b" * 40


def pin(sha=DIGEST):
    return {"tag": "v1.10.2611", "commit": COMMIT, "dxcompiler_sha256": sha}


class Base(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.out = io.StringIO()
        self._redirect = contextlib.redirect_stdout(self.out)
        self._redirect.__enter__()

    def tearDown(self):
        self._redirect.__exit__(None, None, None)
        self._tmp.cleanup()

    def files(self, folder, dll=DLL_BYTES, licences=True):
        folder.mkdir(parents=True, exist_ok=True)
        if dll is not None:
            (folder / "dxcompiler.dll").write_bytes(dll)
        if licences:
            (folder / "LICENSE.TXT").write_text("NCSA (made-up)\n")
            (folder / "ThirdPartyNotices.txt").write_text("notices (made-up)\n")
        return folder


class Pin(Base):
    def test_the_repositorys_pin_is_well_formed(self):
        p = dxc.load_pin()
        self.assertEqual(p["tag"], "v1.10.2611")
        self.assertEqual(len(p["commit"]), 40)

    def test_a_short_commit_or_a_bad_checksum_is_refused(self):
        f = self.tmp / "pin.json"
        f.write_text(json.dumps({"tag": "v1", "commit": "b6a4228", "dxcompiler_sha256": None}))
        with self.assertRaises(dxc.Fail):
            dxc.load_pin(f)
        f.write_text(json.dumps({"tag": "v1", "commit": COMMIT, "dxcompiler_sha256": "ABC"}))
        with self.assertRaises(dxc.Fail):
            dxc.load_pin(f)


class Stage(Base):
    def setUp(self):
        super().setUp()
        self.pkg = self.tmp / "pkg"
        self.pkg.mkdir()
        (self.pkg / "THIRD-PARTY-LICENSES.txt").write_text("crates\n")

    def test_a_matching_dll_ships_beside_the_programs_with_its_licences(self):
        src = self.files(self.tmp / "dxc")
        self.assertTrue(dxc.stage(src, self.pkg, pin()))
        self.assertEqual((self.pkg / "dxcompiler.dll").read_bytes(), DLL_BYTES)
        self.assertTrue((self.pkg / "DXC-LICENSE.TXT").is_file())
        self.assertTrue((self.pkg / "DXC-ThirdPartyNotices.txt").is_file())
        notices = (self.pkg / "THIRD-PARTY-LICENSES.txt").read_text()
        self.assertIn("NCSA", notices)
        self.assertIn(COMMIT, notices)

    def test_a_missing_dll_is_said_and_the_package_goes_on_without_it(self):
        self.assertFalse(dxc.stage(self.tmp / "nothing", self.pkg, pin()))
        self.assertIn("::warning", self.out.getvalue())
        self.assertIn("WITHOUT DXC", self.out.getvalue())
        self.assertFalse((self.pkg / "dxcompiler.dll").exists())

    def test_nothing_pinned_and_nothing_there_is_said_too(self):
        self.assertFalse(dxc.stage(self.tmp / "nothing", self.pkg, pin(None)))
        self.assertIn("no dxcompiler.dll checksum is pinned", self.out.getvalue())

    def test_require_makes_a_missing_dll_fail(self):
        with self.assertRaises(dxc.Fail):
            dxc.stage(self.tmp / "nothing", self.pkg, pin(), require=True)

    def test_a_wrong_dll_fails(self):
        src = self.files(self.tmp / "dxc", dll=b"another file")
        with self.assertRaisesRegex(dxc.Fail, "does not match"):
            dxc.stage(src, self.pkg, pin())
        self.assertFalse((self.pkg / "dxcompiler.dll").exists())

    def test_a_dll_with_no_pinned_checksum_fails(self):
        src = self.files(self.tmp / "dxc")
        with self.assertRaisesRegex(dxc.Fail, "pins no checksum"):
            dxc.stage(src, self.pkg, pin(None))

    def test_a_dll_without_its_licence_texts_fails(self):
        src = self.files(self.tmp / "dxc", licences=False)
        with self.assertRaisesRegex(dxc.Fail, "licence"):
            dxc.stage(src, self.pkg, pin())
        self.assertFalse((self.pkg / "dxcompiler.dll").exists())

    def test_main_exits_1_with_an_error_annotation(self):
        src = self.files(self.tmp / "dxc", dll=b"another file")
        f = self.tmp / "pin.json"
        f.write_text(json.dumps(pin()))
        self.assertEqual(dxc.main(["stage", "--from", str(src), "--into", str(self.pkg), "--pin", str(f)]), 1)
        self.assertIn("::error", self.out.getvalue())


class ArtifactAndFetch(Base):
    def test_the_artifact_holds_the_dll_its_checksum_and_licences(self):
        src = self.files(self.tmp / "src", dll=None)
        build = self.files(self.tmp / "build" / "Release" / "bin", licences=False)
        out = self.tmp / "out"
        self.assertEqual(dxc.make_artifact(src, build.parents[1], out, pin()), DIGEST)
        self.assertEqual((out / "dxcompiler.dll.sha256").read_text(), f"{DIGEST}  dxcompiler.dll\n")
        for name in ("LICENSE.TXT", "ThirdPartyNotices.txt", "BUILD-INFO.txt"):
            self.assertTrue((out / name).is_file(), name)
        self.assertIn(COMMIT, (out / "BUILD-INFO.txt").read_text())

    def test_two_dlls_or_none_under_the_build_fail(self):
        src = self.files(self.tmp / "src", dll=None)
        with self.assertRaisesRegex(dxc.Fail, "found 0"):
            dxc.make_artifact(src, self.tmp / "empty", self.tmp / "out", pin())
        self.files(self.tmp / "b" / "one", licences=False)
        self.files(self.tmp / "b" / "two", licences=False)
        with self.assertRaisesRegex(dxc.Fail, "found 2"):
            dxc.make_artifact(src, self.tmp / "b", self.tmp / "out", pin())

    def test_fetch_unpacks_only_the_artifacts_files_flat(self):
        z = self.tmp / "dxc.zip"
        with zipfile.ZipFile(z, "w") as w:
            w.writestr("dxc/dxcompiler.dll", DLL_BYTES)
            w.writestr("dxc/LICENSE.TXT", "l")
            w.writestr("dxc/ThirdPartyNotices.txt", "t")
            w.writestr("../evil.exe", "x")
        into = self.tmp / "got"
        dxc.fetch(z.as_uri(), into)
        self.assertEqual(sorted(p.name for p in into.iterdir()), ["LICENSE.TXT", "ThirdPartyNotices.txt", "dxcompiler.dll"])
        self.assertTrue(dxc.stage(into, self.files(self.tmp / "pkg", dll=None, licences=False), pin()))

    def test_a_failed_fetch_is_an_error_not_a_traceback(self):
        with self.assertRaisesRegex(dxc.Fail, "could not fetch"):
            dxc.fetch((self.tmp / "absent.zip").as_uri(), self.tmp / "got")


class Workflows(unittest.TestCase):
    def read(self, name):
        return (ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")

    def test_the_build_workflow_is_by_hand_only_and_uses_the_pin(self):
        text = self.read("dxc.yml")
        on = text.split("\non:", 1)[1].split("\npermissions:", 1)[0]
        self.assertIn("workflow_dispatch", on)
        for event in ("push", "pull_request", "schedule", "merge_group"):
            self.assertNotIn(f"  {event}", on, event)
        self.assertNotIn("secrets.", text)
        self.assertIn("tools/release/dxc.py pin", text)
        self.assertIn("submodules: recursive", text)

    def test_the_build_turns_off_what_dxcompiler_does_not_need(self):
        # The predefined cache turns the tests on; on Windows they need TAEF (#10259).
        text = self.read("dxc.yml")
        configure = text.split("name: Configure", 1)[1].split("- name:", 1)[0]
        cache = configure.index("PredefinedParams.cmake")
        for flag in ("-DHLSL_INCLUDE_TESTS=OFF", "-DSPIRV_BUILD_TESTS=OFF", "-DLLVM_INCLUDE_TESTS=OFF", "-DHLSL_BUILD_DXILCONV=OFF"):
            self.assertGreater(configure.index(flag), cache, flag)
        self.assertIn("--target dxcompiler", text)

    def test_the_shared_build_stages_dxc_before_signing_and_zipping(self):
        # release.yml and nightly.yml both package through build.yml (test_build_workflow.py).
        text = self.read("build.yml")
        stage = text.index("tools/release/dxc.py stage")
        self.assertLess(stage, text.index("name: Sign the Windows programs"))
        self.assertLess(stage, text.index("7z a -tzip"))
        self.assertIn("tools/release/dxc.py fetch", text)
        self.assertIn("vars.DXC_URL", text)
        self.assertIn('"dist/$name/"', text.split("dxcompiler.dll engine/target/release/DXC-LICENSE.TXT", 1)[1].split("\n", 1)[0])
        for name in ("release.yml", "nightly.yml"):
            self.assertIn("uses: ./.github/workflows/build.yml", self.read(name), name)

if __name__ == "__main__":
    unittest.main()
