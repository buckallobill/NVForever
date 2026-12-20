"""[design, #5771] `after`: an expectation or a forbidden line counted only past a line,
with synthetic logs, without game data."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from smoke.expect import Expect, ScenarioError, check_forbid, check_one, check_order  # noqa: E402

LOG = [
    "combat: Ganger hits the player for 3.0 (god mode: no damage taken)",
    "seamless: crossed 0x000D6FB0 into the room",
    "alert: Ganger Combat → Lost: lost sight",
    "seamless: crossed 0x000D7031 into the hall",
]


class AfterTests(unittest.TestCase):
    def test_a_forbidden_line_counts_only_past_the_line(self):
        hit = {"re": "hits the player", "after": "seamless: crossed 0x000D6FB0"}
        self.assertTrue(check_forbid(Expect.parse(hit), LOG).ok, "the hit came before the crossing")
        late = LOG + ["combat: Ganger hits the player for 3.0 (god mode: no damage taken)"]
        result = check_forbid(Expect.parse(hit), late)
        self.assertFalse(result.ok)
        self.assertEqual(result.context, ["combat: Ganger hits the player for 3.0 (god mode: no damage taken)"])

    def test_no_such_line_forbids_nothing_and_misses_an_expectation(self):
        never = {"re": "hits the player", "after": "seamless: crossed 0x00000001"}
        self.assertTrue(check_forbid(Expect.parse(never), LOG).ok)
        result = check_one(Expect.parse(never), LOG)
        self.assertFalse(result.ok)
        self.assertEqual(result.what, "missing")

    def test_an_expectation_and_its_count_take_only_the_lines_past_it(self):
        crossed = {"re": "seamless: crossed", "after": "Combat → Lost"}
        self.assertTrue(check_one(Expect.parse({**crossed, "count": 1}), LOG).ok)
        self.assertFalse(check_one(Expect.parse({"re": "hits the player", "after": "crossed 0x000D6FB0"}), LOG).ok)

    def test_an_order_step_is_looked_for_past_its_line(self):
        seq = [Expect.parse({"re": "seamless: crossed"}), Expect.parse({"re": "seamless: crossed", "after": "Combat → Lost"})]
        out = check_order(seq, LOG)
        self.assertTrue(all(o.ok for o in out), [o.detail for o in out])
        seq = [Expect.parse({"re": "Combat → Lost"}), Expect.parse({"re": "hits the player", "after": "Combat → Lost"})]
        self.assertFalse(check_order(seq, LOG)[-1].ok)

    def test_after_needs_text_or_re_and_a_good_regex(self):
        for item in [{"json": "a.b", "after": "x"}, {"gap": ["a", "b"], "range": [0, 1], "after": "x"}, {"re": "x", "after": "("}]:
            with self.subTest(item=item), self.assertRaises(ScenarioError):
                Expect.parse(item)


if __name__ == "__main__":
    unittest.main()
