"""tools/capture/camera_recoil: the in-game scripts, the log's reading and the clip's turn."""
import math
import re
import sys
import tempfile
import unittest
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "camera_recoil"


def load(name):
    """A module of the folder; casino_luck has an analyze.py and a make_scripts.py too."""
    import importlib.util
    spec = importlib.util.spec_from_file_location(f"camera_recoil_{name}", FOLDER / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


analyze, clip_turn, make_scripts = load("analyze"), load("clip_turn"), load("make_scripts")


class Scripts(unittest.TestCase):
    def test_every_plan_writes_whole_scripts(self):
        for plan in make_scripts.PLANS:
            files = make_scripts.scripts(plan)
            text = "\n".join(files.values())
            self.assertNotIn("@", text, plan)
            self.assertNotRegex(text, r"\bsW\b")
            for called in re.findall(r'CompileScript "(\w+)\.gek"', text):
                self.assertIn(f"user_defined_functions/{called}.gek", files, plan)
            for name, body in files.items():
                self.assertEqual(len(re.findall(r"^\s*if\b", body, re.M)), len(re.findall(r"^\s*endif\b", body, re.M)), f"{plan} {name}")

    def test_only_the_trigger_plans_press_the_controls_to_fire(self):
        fires = {p: ("lk_down.gek" in t["user_defined_functions/lk_loop.gek"], "lk_call.gek" in t["user_defined_functions/lk_loop.gek"])
                 for p, t in ((p, make_scripts.scripts(p)) for p in make_scripts.PLANS)}
        self.assertEqual(fires, {"recoil2": (False, True), "recoil3b": (True, False), "scopes": (True, False), "blows": (True, False)})


class Log(unittest.TestCase):
    def log(self, nod, pitch=0.0, reload=()):
        """One gun fired once from the hip; `nod` and `reload`: degrees up, one a frame."""
        f = 0.87
        y = lambda deg: 0.5 + f * math.tan(math.radians(deg))
        lines, n = ["CASE|1|1.0|0|Some Gun|1|0|300|1|Some Gun|1"], 1

        def frame(phase, deg, x=0.0, action=-1):
            nonlocal n
            n += 1
            lines.append(f"T|{n}|{n / 60:.4f}|0|{phase}|1|{x:.5f}|0.00000|0.50000|{y(deg):.5f}|1|1|{action}")
        for _ in range(3):
            frame(4, 0)
        lines.append("SHOT|5|1.1|0|1")
        for deg in nod:
            frame(5, deg, pitch, 4)
        for deg in reload:
            frame(6, deg, pitch, 9)
        frame(61, 0, pitch)
        for _ in range(3):
            frame(71, 1, -1.0)
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "x.log"
            p.write_text("\n\n".join(lines), "latin-1")
            return analyze.report(p)[2].split("|")

    def test_a_nod_is_told_from_a_moved_aim(self):
        row = self.log([1, 6, -13, -2])
        self.assertEqual(row[3:6], ["1", "0.00000", "0.00000"])
        self.assertEqual(row[7:12], ["6.00", "13.00", "0.00", "-", "-"])
        self.assertEqual(self.log([0], pitch=-0.6)[4], "0.60000", "a climb of the aim shows")

    def test_a_reload_is_not_counted_as_the_shot(self):
        self.assertEqual(self.log([0, -2], reload=[-5, -15])[7:12], ["0.00", "2.00", "0.00", "0.00", "15.00"])

    def test_the_printed_outputs_hold_what_the_note_quotes(self):
        text = {n: (FOLDER / f"output/{n}.txt").read_text("utf-8") for n in ("recoil2", "recoil3b")}
        self.assertIn("shots: 80", text["recoil2"])
        self.assertIn("shots: 84", text["recoil3b"])
        for name, t in text.items():
            for row in t.splitlines()[2:-1]:
                self.assertEqual(row.split("|")[4:6], ["0.00000", "0.00000"], f"{name}: {row}")
        self.assertIn("Anti-Materiel Rifle|1|0|6|0.00000|0.00000|0.01516|6.71|13.11|", text["recoil3b"])
        self.assertIn("2hrattack9|6.72|13.11|", (FOLDER / "output/clips.txt").read_text("utf-8"))


class Clip(unittest.TestCase):
    @staticmethod
    def about_x(deg):
        return [math.cos(math.radians(deg / 2)), math.sin(math.radians(deg / 2)), 0.0, 0.0]

    def blocks(self, interpolator, *data):
        link = {"node_name": "Camera1st", "interpolator": 1}
        return [{"type": "NiControllerSequence", "fields": {"controlled_blocks": [link]}}, interpolator, *data]

    def test_keys(self):
        b = self.blocks({"type": "NiTransformInterpolator", "fields": {"data": 2}},
                        {"type": "NiTransformData", "fields": {"num_rotation_keys": 3, "quaternion_keys": [{"time": t, "value": self.about_x(d)} for t, d in ((0, 10), (1, 16.7), (2, -3.1))]}})
        self.assertEqual(clip_turn.line("c", b), "c|6.70|13.10|0.00 to 0.00|0.00 to 0.00")

    def test_a_compressed_spline(self):
        packed = [round(v * 32767) for d in (0, 0, 0, 4, 4, 4, 4, 0, 0) for v in self.about_x(d)]
        b = self.blocks({"type": "NiBSplineCompTransformInterpolator", "fields": {"rotation_handle": 2, "spline_data": 2, "basis_data": 3, "rotation_offset": 0.0, "rotation_half_range": 1.0}},
                        {"type": "NiBSplineData", "fields": {"compact_control_points": [7, 7] + packed}}, {"type": "NiBSplineBasisData", "fields": {"num_control_points": 9}})
        self.assertEqual(clip_turn.line("c", b), "c|4.00|0.00|0.00 to 0.00|0.00 to 0.00")

    def test_no_track(self):
        self.assertEqual(clip_turn.line("c", [{"type": "NiControllerSequence", "fields": {"controlled_blocks": []}}]), "c|no Camera1st track")


if __name__ == "__main__":
    unittest.main()
