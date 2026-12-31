"""tools/capture/casino_luck: the plans, the in-game scripts' shape, the counts and the INI edit."""
import contextlib
import io
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "casino_luck"
sys.path.insert(0, str(FOLDER))

import analyze  # noqa: E402
import blackjack_rule  # noqa: E402
import make_scripts  # noqa: E402
import pack_reels  # noqa: E402
import plans  # noqa: E402
import run_repeat  # noqa: E402
import slots_payouts  # noqa: E402
import slots_rule  # noqa: E402


def block(k, game, luck, nets, end="rounds", clamp=3, read=None):
    """A block's log lines, as the scripts write them; a made-up status line for each result."""
    chips, out = 1000, [f"BLK|1|1.0|{k}|{game}|0|{luck}|{read or luck}|{2 if game == 2 else 1}|1|1000|1|{clamp}|0"]
    out.append(f"OBS|2|1.1|{k}|1000|{chips}|1|0||0|0|Deal|")
    for x in nets:
        chips += x
        text = "You break even" if x == 0 else f"You {'win' if x > 0 else 'lose'} {abs(x)} chip(s)"
        out += [f"OBS|3|1.2|{k}|1000|{chips}|1|0|{text}|1|0|Deal|", f"OBS|4|1.3|{k}|1000|{chips}|1|0|{text}|0|0|Deal|"]
    return out + ([f"END|5|1.4|{k}|{end}|{len(nets)}"] if end else [])


class SlotsRule(unittest.TestCase):
    def test_the_shares_add_up(self):
        for luck in range(1, 11):
            shares = slots_rule.rule(luck)
            self.assertAlmostEqual(sum(shares), 1)
            self.assertEqual(luck > 5, shares[2] > 0)
        self.assertAlmostEqual(1 - slots_rule.rule(10)[0], .75 * 475 / 2197 + .25 * .8)

    def test_it_counts_the_kinds_of_line(self):
        lines = block(0, 1, 7, [-1, 2, 5, 30]) + block(1, 1, 7, [2], end=None)
        self.assertEqual(slots_rule.count(lines), {7: [1, 1, 0, 1, 1, 0]})
        lucky = [x.replace("You win", "You feel lucky. You win") for x in block(0, 1, 7, [2, 10])]
        self.assertEqual(slots_rule.count(lucky), {7: [0, 0, 1, 0, 0, 1]})

    def test_the_chance_of_a_chi_squared(self):
        # The 5% points of the usual tables.
        for df, x in ((1, 3.841), (2, 5.991), (5, 11.070), (10, 18.307), (29, 42.557)):
            self.assertAlmostEqual(slots_rule.chance(x, df), .05, places=3)


class SlotsPayouts(unittest.TestCase):
    def test_the_prizes_by_the_reels(self):
        for reels, pays in (("bbb", 10), ("GGG", 60), ("OOO", 100), ("CCC", 10), ("-C7", 2), ("C-C", 5), ("CC-", 5), ("---", 0), ("bB7", 0)):
            self.assertEqual(slots_payouts.prize(reels), pays, reels)

    def test_a_win_comes_on_top_of_the_bet(self):
        lines = block(0, 1, 7, [-1, 2, 60])
        self.assertEqual([x[1:4] for x in slots_payouts.spins(lines)], [(1, -1, -1), (1, 2, 2), (1, 60, 60)])

    def test_what_a_chip_brings_back(self):
        self.assertAlmostEqual(slots_payouts.back(5), .862, places=3)
        self.assertAlmostEqual(slots_payouts.back(10), 2.521, places=3)

    def test_the_printed_counts(self):
        with tempfile.TemporaryDirectory() as d:
            log, table, out = Path(d) / "a.log", Path(d) / "a.csv", io.StringIO()
            log.write_text("\n".join(block(0, 1, 7, [-1, 2, 60])), encoding="utf-8")
            # A loss of a batch whose losses were photographed too late is left out.
            table.write_text("batch,reels,prize,bet\nw-reels4,GGG,60,1\nw-reels4,-C-,0,1\nw-reels1,CCC,0,1\nw-reels1,OOO,100,1\n")
            with contextlib.redirect_stdout(out):
                slots_payouts.main([str(log), "--reels", str(table)])
        for want in ("3 spins; the chips moved by another number than the line said in 0", "pictures: 3, on 2 the reels", "three grapes: paid 60 1 times", "three oranges: paid 100 1 times", ".C.: paid 0 1 times"):
            self.assertIn(want, out.getvalue())
        self.assertNotIn("cherries: paid 0", out.getvalue())


class PackReels(unittest.TestCase):
    def test_the_lost_presses_are_found_by_the_even_delay(self):
        pressed = [0, 210, 400, 650, 830, 1090]
        self.assertEqual(pack_reels.best_shift([t + 40 for t in pressed[2:5]], pressed)[1], 2)


class BlackjackRule(unittest.TestCase):
    def test_the_order_of_the_cards(self):
        def order(total, soft=False):
            return sorted(range(1, 11), key=lambda c: -blackjack_rule.worth(total, soft, c))
        self.assertEqual(order(10)[:6], [1, 10, 9, 8, 7, 6])
        self.assertEqual(order(6)[:4], [5, 4, 1, 10])
        self.assertEqual(order(18, True)[:3], [3, 2, 1])
        # 16 counts for something without an ace only.
        self.assertGreater(blackjack_rule.worth(6, False, 10), blackjack_rule.worth(5, False, 1))
        self.assertEqual(blackjack_rule.worth(5, False, 1), blackjack_rule.worth(5, False, 10))

    def test_the_rule_gives_the_saved_shares(self):
        saved = json.loads(blackjack_rule.SHARES.read_text(encoding="utf-8"))
        self.assertEqual(len(saved), 30)
        for luck, way in ((1, "stay"), (5, "hit1"), (10, "double")):
            shares = blackjack_rule.play((luck, way, 1000))
            self.assertAlmostEqual(sum(shares), 1)
            for a, b in zip(shares, saved[f"{luck} {way}"]):
                self.assertAlmostEqual(a, b, delta=.02)

    def test_it_counts_the_kinds_of_hand(self):
        lines = block(0, 2, 8, [4, -4, -2, 0, 3, 4])
        lines[-3:-1] = [x.replace("You win", "You feel lucky. You win") for x in lines[-3:-1]]
        with tempfile.TemporaryDirectory() as d:
            log = Path(d, "luck_x.log")
            log.write_text("\n".join(lines), encoding="latin-1")
            self.assertEqual(blackjack_rule.count(analyze.read([log])), {(8, "double"): [1, 1, 1, 1, 1, 0, 1]})


class Plans(unittest.TestCase):
    def test_the_rounds_a_level(self):
        rounds = {}
        for name in ("full1", "full3"):
            p = plans.plans()[name]
            for i in p["order"]:
                c = p["cells"][i]
                if "extra" not in c:
                    key = c["game"], c["policy"], c["luck"]
                    rounds[key] = rounds.get(key, 0) + c["rounds"]
        for luck in range(1, 11):
            self.assertEqual((rounds["slots", "spin", luck], rounds["blackjack", "double", luck]), (2000, 2000))
        small = plans.plans()["repeat"]
        self.assertEqual({(c["game"], c["luck"]) for c in small["cells"]}, set(analyze.FIRST))

    def test_the_order_does_not_change(self):
        self.assertEqual(plans.plans(), plans.plans())


class Scripts(unittest.TestCase):
    def test_every_script_is_whole(self):
        for name, plan in plans.plans().items():
            files = make_scripts.scripts(plan)
            names = {Path(f).name for f in files}
            for rel, text in files.items():
                text.encode("ascii")
                self.assertNotIn("@", text, (name, rel))
                depth = 0
                for line in map(str.strip, text.splitlines()):
                    depth += line.startswith("if ") - (line == "endif")
                    self.assertGreaterEqual(depth, 0, (name, rel))
                    log = re.search(r'sv_Construct "([^"]*)"(.*)', line)
                    if log:
                        fields, values = re.findall(r"%[.\d]*[gfz]", log[1]), re.findall(r"\([^)]*\)|\S+", log[2])
                        self.assertEqual(len(fields), len(values), (name, rel, line))
                self.assertEqual(depth, 0, (name, rel))
                for wanted in re.findall(r'CompileScript "([^"]+)"', text):
                    self.assertIn(wanted, names, (name, rel))
                self.assertEqual(set(re.findall(r'WriteStringToFile "([^"]+)"', text)) - {plan["name"] + ".log", plan["name"] + "_state.log"}, set())


class Counts(unittest.TestCase):
    def read(self, lines):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "luck_x.log"
            p.write_text("\n".join(["RUN|1.0|luck_x|6.48|57.3", *lines]) + "\n", encoding="latin-1")
            return analyze.read([p])

    def test_wins_pushes_and_a_block_cut_off(self):
        blocks = self.read(block(0, 2, 10, [2, -2, 0]) + block(1, 2, 10, [2, 2], end=None) + block(1, 2, 10, [-2, -2, 2]) + block(2, 1, 5, [5, -1], read=4))
        self.assertEqual([b["end"] for b in blocks], ["rounds", "cut off", "rounds", "rounds"])
        self.assertEqual([[r[0] for r in b["rounds"]] for b in blocks], [[2, -2, 0], [2, 2], [-2, -2, 2], [5, -1]])
        self.assertTrue(all(r[0] == r[1] for b in blocks for r in b["rounds"]))
        # Neither the block cut off nor the one with another Luck counts.
        self.assertEqual(analyze.won([b for b in blocks if analyze.counts(b)]), (2, 6))
        self.assertEqual(analyze.won(blocks[:3], 2), (3, 6))

    def test_the_trend(self):
        slope, lo, hi, p = analyze.trend({1: (100, 1000), 5: (300, 1000), 9: (500, 1000)})
        self.assertAlmostEqual(slope, 0.05)
        self.assertTrue(lo < 0.05 < hi and p < 1e-6)

    def test_the_repeat_prints_six_comparisons_and_the_crashes(self):
        lines, k = [], 0
        for (game, luck), (wins, n) in analyze.FIRST.items():
            w = round(100 * wins / n)
            lines += block(k, 1 if game == "slots" else 2, luck, [2] * w + [-1] * (100 - w))
            k += 1
        lines += block(k, 2, 10, [2] * 21, end=None)
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()) as out:
            p = Path(d) / "luck_repeat.log"
            p.write_text("\n".join(lines) + "\n", encoding="latin-1")
            analyze.repeat([p])
        self.assertEqual(out.getvalue().count("this run minus the first"), 6)
        self.assertEqual(out.getvalue().count("below 10: yes"), 2)
        self.assertIn("Luck 10:   1 of   2 starts   after 21:1", out.getvalue())


class Repeat(unittest.TestCase):
    def test_the_settings_go_in_once(self):
        text = "[General]\niFPSClamp=0\nsLanguage=ENGLISH\n[Display]\nbFull Screen=1\nbfull screen=1\n[Other]\niFPSClamp=9\n[General]\niFPSClamp=7\n"
        out = run_repeat.with_settings(text, {"General": {"iFPSClamp": "3"}, "Display": {"bFull Screen": "0"}, "New": {"a": "1"}})
        self.assertEqual(out.split("\r\n"), ["[General]", "iFPSClamp=3", "sLanguage=ENGLISH", "[Display]", "bFull Screen=0", "[Other]", "iFPSClamp=9", "[General]", "", "[New]", "a=1", ""])

    def test_steams_own_folder_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            game = Path(d) / "steamapps" / "common" / "Fallout New Vegas"
            game.mkdir(parents=True)
            self.assertIn("Steam's own folder", run_repeat.problems(game)[0])
            other = Path(d) / "copy"
            other.mkdir()
            self.assertIn("nvse_loader.exe is missing", run_repeat.problems(other))
            (other / "d3d9.dll").write_bytes(b"")
            self.assertTrue(any("d3d9.dll" in p for p in run_repeat.problems(other)))

    def test_a_copy_is_prepared(self):
        with tempfile.TemporaryDirectory() as d:
            game = Path(d)
            (game / "Fallout_default.ini").write_text("[General]\n[Display]\n")
            plan = plans.plans()["repeat"]
            run_repeat.prepare(game, plan)
            run_repeat.prepare(game, plan)
            self.assertIn("iFPSClamp=3", (game / "FalloutPrefs.ini").read_text())
            self.assertNotIn("iFPSClamp", (game / "Fallout_default.ini.before-casino-luck").read_text())
            self.assertTrue((game / "Data/NVSE/user_defined_functions/lk_loop.gek").is_file())
            self.assertEqual(run_repeat.done(game, plan), 0)
            (game / "luck_repeat_state.log").write_text("41")
            self.assertEqual(run_repeat.done(game, plan), 41)


if __name__ == "__main__":
    unittest.main()
