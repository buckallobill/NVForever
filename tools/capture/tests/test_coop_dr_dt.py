"""Tests for tools/capture/coop_dr_dt/check.py: log lines written by hand, no game data."""
import contextlib
import importlib.util
import io
import os
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = importlib.util.spec_from_file_location("coop_dr_dt_check", os.path.join(os.path.dirname(HERE), "coop_dr_dt", "check.py"))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)


def hit(sent, lost, blast=False):
    lines = [f"co-op: 0x1 hit this player for {sent} in the host's world", f"combat: X hits the player for {lost}, health 1/1"]
    return lines + (["combat: blast Y (another game's) on 0x2: z"] if blast else [])


class CoopDrDt(unittest.TestCase):
    def run_on(self, shot, blast):
        lines = ["console: DRCOOP DR 0", *hit(50, 40), "console: DRCOOP DR 30", *hit(50, shot), *hit(100, blast, True)]
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "p2.log")
            with open(path, "w", encoding="utf-8") as f:
                f.write("\n".join(lines))
            with contextlib.redirect_stdout(io.StringIO()):
                return check.main(path)

    def test_a_shot_takes_dr_first_and_a_blast_dt_first(self):
        self.assertEqual(self.run_on(25, 63), 0)

    def test_the_other_order_fails(self):
        self.assertEqual(self.run_on(28, 63), 1)
        self.assertEqual(self.run_on(25, 60), 1)


if __name__ == "__main__":
    unittest.main()
