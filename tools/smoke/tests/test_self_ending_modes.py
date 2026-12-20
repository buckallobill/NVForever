"""A launch whose mode ends by itself gets no `--run-seconds` (smoke/runner.py
ends_by_itself): a benchmark, and the settings sweep's driver, which refuses it."""

import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from smoke.runner import ends_by_itself  # noqa: E402


class EndsByItselfTests(unittest.TestCase):
    def test_a_benchmark_in_either_form(self):
        self.assertTrue(ends_by_itself(["--benchmark", "saloon-interior", "--size", "960x540"]))
        self.assertTrue(ends_by_itself(["--benchmark=all"]))

    def test_the_settings_sweep_in_either_form(self):
        self.assertTrue(ends_by_itself(["--benchmark-sweep", "--benchmark-sweep-plan"]))
        self.assertTrue(ends_by_itself(["--benchmark-sweep=long", "--benchmark-sweep-plan"]))

    def test_other_launches_and_other_benchmark_options(self):
        self.assertFalse(ends_by_itself(["--cell", "Goodsprings", "--play"]))
        # An option that only shares the prefix chooses no mode.
        self.assertFalse(ends_by_itself(["--benchmark-out", "x"]))
        self.assertFalse(ends_by_itself(["--benchmark-sweep-plan"]))
        self.assertFalse(ends_by_itself([]))


if __name__ == "__main__":
    unittest.main()
