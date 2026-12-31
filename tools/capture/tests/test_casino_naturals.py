"""tools/capture/casino_luck/naturals.py: what it tells of naturals and of the bets lost undoubled."""
import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "casino_luck"))

import naturals  # noqa: E402

LINES = ("win 4", "lose 4", "lose 2", "win 0", "win 3", "lose 2")


def log():
    """A block of doubled hands at bet 2, as the in-game scripts write it."""
    chips, out = 1000, ["BLK|1|1.0|0|2|0|8|8|2|1|1000|1|3|0", "OBS|2|1.1|0|1000|1000|2|0||0|0|Deal|"]
    for line in LINES:
        verb, n = line.split()
        chips += int(n) * (1 if verb == "win" else -1)
        text = f"You {line} chip(s)" if n != "0" else "You break even"
        out += [f"OBS|3|1.2|0|1000|{chips}|2|0|{text}|{on}|0|Deal|" for on in (1, 0)]
    return "\n".join(out + [f"END|5|1.4|0|rounds|{len(LINES)}"])


class Naturals(unittest.TestCase):
    def test_it_tells_naturals_and_undoubled_losses(self):
        with tempfile.TemporaryDirectory() as d:
            path, table = Path(d, "luck_x.log"), Path(d, "cards.csv")
            path.write_text(log(), encoding="latin-1")
            table.write_text("way,line,player,dealer\ndouble,lost,10 9,1 10\ndouble,lost,10 6 9,10 9\nhit1,even,1 10,10 1\n", encoding="utf-8")
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                naturals.main([str(path), "--cards", str(table)])
        for line in ("bet 2, double: 6 hands: -4 1, -2 2, +0 1, +3 1, +4 1", "lost the bet undoubled: 2 (33.3%)", "naturals: 1, each +3 (1.5 times the bet)",
                     "dealer, double: 2 cards 1", "nobody, double: 3 cards 1", "both, hit1: 2 cards 1", "ace first 1"):
            self.assertIn(line, out.getvalue())


if __name__ == "__main__":
    unittest.main()
