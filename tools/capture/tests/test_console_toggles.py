"""tools/capture/console_toggles: the jobs' lines, and that the saved output says what the notes say."""
import importlib.util
import re
import unittest
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "console_toggles"
SPEC = importlib.util.spec_from_file_location("console_toggles", FOLDER / "console_toggles.py")
toggles = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(toggles)


def output(name="console_toggles"):
    """The saved output: {job: {marker: [printed lines]}}."""
    jobs, lines = {}, None
    for line in (FOLDER / "output" / f"{name}.txt").read_text("utf-8").splitlines():
        if m := re.fullmatch(r"===== (.+) =====", line):
            job = jobs.setdefault(m[1], {})
        elif line.startswith("## "):
            lines = job.setdefault(line[3:], [])
        elif line.strip() and not line.startswith("#"):
            lines.append(line)
    return jobs


class Output(unittest.TestCase):
    def setUp(self):
        self.jobs = output()

    def words(self, job, marker):
        # tgm off with both on names demigod mode first: the last line is its own state.
        return self.jobs[job][marker][-1]

    def test_every_toggle_but_two_tells_its_state(self):
        same = [t for t in toggles.TOGGLES if self.words("baseline", f"first {t}") == self.words("baseline", f"second {t}")]
        # tdm is turned off by tgm just before it, so its second line is "enabled" again.
        self.assertEqual(same, ["tdm", "tlv", "ToggleLODLand"])

    def test_a_load_keeps_a_toggle_and_a_restart_does_not(self):
        for t in toggles.TOGGLES:
            with self.subTest(t):
                self.assertEqual(self.words("load", f"again {t}"), self.words("baseline", f"second {t}"))
                self.assertEqual(self.words("restart", f"again {t}"), self.words("baseline", f"first {t}"))

    def test_demigod_mode_by_what_tgm_says(self):
        said = {j: "Demigod Mode disabled" in self.jobs[j][m] for j, m in [("baseline", "second tgm"), ("load", "again tgm"), ("restart", "again tgm")]}
        self.assertEqual(said, {"baseline": True, "load": True, "restart": False})

    def test_the_main_menu_keeps_a_toggle(self):
        for t in toggles.MENU:
            with self.subTest(t):
                self.assertNotEqual(self.words("menu", f"first {t}"), self.words("menu", f"again {t}"))

    def test_god_mode_by_health(self):
        lost = {j: len(set(self.jobs[j][m])) == 2 for j, m in [("load", "health after load"), ("restart", "health after restart"), ("menu", "health after main menu")]}
        self.assertEqual(lost, {"load": False, "restart": True, "menu": False})


class Jobs(unittest.TestCase):
    def test_each_toggle_is_typed_under_its_marker(self):
        lines = toggles.jobs("test")["load"]
        for t in toggles.TOGGLES:
            for tag in ("first", "again"):
                self.assertEqual(lines[lines.index(f'PrintToConsole "## {tag} {t}"') + 1], t)

    def test_only_the_save_job_saves(self):
        saving = [n for n, lines in toggles.jobs("test").items() if any(x.startswith("save ") for x in lines)]
        self.assertEqual(saving, ["save"])


if __name__ == "__main__":
    unittest.main()
