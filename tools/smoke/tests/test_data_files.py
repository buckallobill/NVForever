"""`data_files`: a scenario that loads a mod the repository cannot ship is skipped, not
failed, on a machine whose Data folder lacks it (#4722); no game assets."""
import argparse
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from smoke import cli, runner  # noqa: E402
from smoke.plan import plan  # noqa: E402
from smoke.scenarios import ScenarioError, load_text  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
# Plugins no plain Fallout: New Vegas install has: Fallout 3's and Tale of Two Wastelands'.
TTW_PLUGINS = {"Fallout3.esm", "Anchorage.esm", "ThePitt.esm", "BrokenSteel.esm", "PointLookout.esm", "Zeta.esm", "TaleOfTwoWastelands.esm", "YUPTTW.esm"}


def suite(data_files: str = '["JustAssortedMods.esp"]'):
    return load_text("\n".join([
        "[[scenario]]", 'name = "jam"', 'paths = ["tools/smoke/"]',
        'args = ["--play", "--plugins", "FalloutNV.esm", "JustAssortedMods.esp"]',
        "run_seconds = 1", f"data_files = {data_files}", 'expect = ["run finished"]',
    ]))


class DataFilesTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="nvf data files ")
        self.addCleanup(self.temp.cleanup)
        self.data = Path(self.temp.name) / "Data"
        self.data.mkdir()
        (self.data / "FalloutNV.esm").write_bytes(b"")
        self.out = Path(self.temp.name) / "out"
        self.out.mkdir()

    def env(self):
        return runner.Env(repo=Path(self.temp.name), out=self.out, exe=Path("absent.exe"), data=str(self.data), fnvtool=None)

    def test_parsed(self):
        self.assertEqual(suite().scenarios[0].data_files, ["JustAssortedMods.esp"])
        self.assertEqual(suite("[]").scenarios[0].data_files, [])

    def test_absent_file_is_missing_and_present_one_is_not_whatever_its_case(self):
        s = suite().scenarios[0]
        self.assertEqual(runner.missing_data_files(s, self.data), ["JustAssortedMods.esp"])
        (self.data / "justassortedmods.ESP").write_bytes(b"")
        self.assertEqual(runner.missing_data_files(s, self.data), [])

    def test_a_path_under_data_is_held_only_when_every_folder_is_whatever_its_case(self):
        s = suite('["NVSE/user_defined_functions/MCMExtender/MenuLoop.gek", "MCM/a.json"]').scenarios[0]
        self.assertEqual(runner.missing_data_files(s, self.data), ["NVSE/user_defined_functions/MCMExtender/MenuLoop.gek", "MCM/a.json"])
        (self.data / "nvse" / "User_Defined_Functions" / "mcmextender").mkdir(parents=True)
        (self.data / "mcm").mkdir()
        (self.data / "mcm" / "A.JSON").write_bytes(b"")
        self.assertEqual(runner.missing_data_files(s, self.data), ["NVSE/user_defined_functions/MCMExtender/MenuLoop.gek"])
        (self.data / "nvse" / "User_Defined_Functions" / "mcmextender" / "menuloop.GEK").write_bytes(b"")
        self.assertEqual(runner.missing_data_files(s, self.data), [])

    def test_no_data_folder_given_or_readable_is_not_a_skip_reason_by_itself(self):
        s = suite().scenarios[0]
        self.assertEqual(runner.missing_data_files(s, None), [])
        self.assertEqual(runner.missing_data_files(s, self.data / "gone"), ["JustAssortedMods.esp"])

    def test_run_skips_without_launching(self):
        s = suite()
        launch = plan(s, s.scenarios)[0]
        with mock.patch.object(runner.subprocess, "Popen", side_effect=AssertionError("launched without its mod")) as start:
            verdicts = cli.run_launches([launch], self.env(), None, 1, argparse.Namespace(context=3), lambda _: None)
        start.assert_not_called()
        self.assertEqual([v.status for v in verdicts], ["SKIP"])
        self.assertIn("JustAssortedMods.esp", verdicts[0].reason)

    def test_scenes_that_load_tale_of_two_wastelands_say_so(self):
        """Without `data_files` or a variable of their own they fail on the base game instead
        of being skipped (#10235)."""
        texts = [p.read_text(encoding="utf-8") for p in sorted((REPO / "tools" / "smoke" / "scenarios").glob("*.toml"))]
        scenes = [s for t in texts if any(f in t for f in TTW_PLUGINS) for s in load_text(t).scenarios]
        named = [s for s in scenes if TTW_PLUGINS & {str(a) for a in s.args}]
        self.assertTrue(named)
        self.assertEqual([s.name for s in named if not TTW_PLUGINS & set(s.data_files) and not any("TTW" in r for r in s.requires)], [])

    def test_unknown_key_still_refused(self):
        with self.assertRaises(ScenarioError):
            load_text('[[scenario]]\nname = "x"\npaths = ["a"]\nargs = ["--play"]\ndata_file = ["a.esp"]\n')


if __name__ == "__main__":
    unittest.main()
