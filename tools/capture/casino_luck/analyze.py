"""Count the casino Luck logs (make_scripts.py says what a log holds) and print the tables.

Usage: python analyze.py LOG [LOG ...]             the main run, or any other
       python analyze.py --early-bird LOG          with and without the Early Bird trait
       python analyze.py --repeat LOG [LOG ...]    the small run, against the counts of 2026-12-28

A round's result is what the menu's status line says, checked against the change in the chips
shown. A block counts if it played all its rounds and its Luck read back as asked; a block that
a crash cut off does not, and was played again. Standard library only.
"""
import math
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

GAME = {1: "slots", 2: "blackjack", 3: "roulette"}
PLAY = {1: "spin", 2: "double", 3: "stay", 4: "hit", 5: "none", 6: "hit1"}
# Wins and rounds counted in the original on 2026-12-28 (casino-luck.md §2), for --repeat.
FIRST = {("slots", 1): (255, 2000), ("slots", 5): (459, 2000), ("slots", 10): (708, 2000),
         ("blackjack", 1): (302, 2000), ("blackjack", 5): (618, 2000), ("blackjack", 10): (1185, 2000)}


def read(paths):
    """The blocks of the logs, each with its rounds in order: (net, chips moved, status line)."""
    blocks = []
    for path in paths:
        cur = last = None
        for line in Path(path).read_text("latin-1").splitlines():
            f = line.strip().split("|")
            if f[0] == "RUN":
                cur = None
            elif f[0] == "BLK" and len(f) >= 14:
                cur = dict(log=Path(path).stem, block=int(float(f[3])), game=GAME[int(f[4])], luck=int(float(f[6])), read=int(float(f[7])), play=PLAY[int(f[8])],
                           clamp=float(f[12]), extra=int(float(f[13])), end="cut off", rounds=[], bet=None, special=None, screen="")
                blocks.append(cur)
                last = None
            elif cur is None:
                continue
            elif f[0] == "SP":
                cur["special"] = [float(x) for x in f[3:]]
            elif f[0] == "OBS" and len(f) >= 12:
                shown, status, visible = int(float(f[5])), f[8], float(f[9])
                cur["screen"] = f[11]
                if last and visible and not last[1]:
                    m = re.search(r"(win|lose) (\d+)", status)
                    net = 0 if "break even" in status else int(m[2]) * (1 if m[1] == "win" else -1) if m else None
                    cur["rounds"].append((net, shown - last[0], status))
                    cur["bet"] = int(float(f[6]))
                    last = (shown, visible)
                elif last and visible:
                    last = (shown, visible)
                else:
                    last = (last[0] if last else shown, visible)
            elif f[0] == "END" and len(f) >= 5:
                cur["end"] = f[4]
                cur = None
    return blocks


def counts(b):
    """Whether a block counts in the tables."""
    return b["end"] == "rounds" and b["luck"] == b["read"]


def pval(z):
    return math.erfc(abs(z) / math.sqrt(2))


def small(p):
    """A p value in words."""
    return "p < 0.0001" if p < 0.0001 else f"p = {p:.4f}"


def wilson(k, n):
    """The 95% interval of a share."""
    z, p = 1.96, k / n
    d = 1 + z * z / n
    c, h = (p + z * z / (2 * n)) / d, z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return c - h, c + h


def trend(cells):
    """Cochran-Armitage over {luck: (wins, rounds)}: the slope a point of Luck, its 95% interval and p."""
    n = sum(b for _, b in cells.values())
    p = sum(a for a, _ in cells.values()) / n
    m = sum(l * b for l, (_, b) in cells.items()) / n
    sxx = sum(b * (l - m) ** 2 for l, (_, b) in cells.items())
    if not sxx or p in (0, 1):
        return None
    slope, se = sum((l - m) * a for l, (a, _) in cells.items()) / sxx, math.sqrt(p * (1 - p) / sxx)
    return slope, slope - 1.96 * se, slope + 1.96 * se, pval(slope / se)


def differ(a, b):
    """The share a minus the share b, its 95% interval, and p."""
    p, q = a[0] / a[1], b[0] / b[1]
    se = math.sqrt(p * (1 - p) / a[1] + q * (1 - q) / b[1])
    both = (a[0] + b[0]) / (a[1] + b[1])
    z = (p - q) / math.sqrt(both * (1 - both) * (1 / a[1] + 1 / b[1]))
    return p - q, p - q - 1.96 * se, p - q + 1.96 * se, pval(z)


def holm(rows):
    """(p, text) rows, printed by p with the Holm-adjusted p."""
    top = 0.0
    for i, (p, text) in enumerate(sorted(rows)):
        top = max(top, min(1.0, p * (len(rows) - i)))
        print(f"  {text}, {small(p)}, by Holm {small(top)}")


def won(blocks, first=None):
    """(wins, rounds) of the blocks, of each one's first rounds only if asked."""
    nets = [r[0] for b in blocks for r in b["rounds"][:first] if r[0] is not None]
    return sum(x > 0 for x in nets), len(nets)


def points(d):
    return f"{100 * d[0]:+.2f} points [{100 * d[1]:+.2f}, {100 * d[2]:+.2f}]"


def group(blocks, *keys):
    out = defaultdict(list)
    for b in blocks:
        out[tuple(b[k] for k in keys)].append(b)
    return dict(sorted(out.items()))


def checks(blocks):
    print("blocks", len(blocks), dict(Counter(b["end"] for b in blocks)), "| rounds", sum(len(b["rounds"]) for b in blocks))
    print("rounds whose status line and chips disagree:", sum(r[0] != r[1] for b in blocks for r in b["rounds"]))
    print("blocks whose Luck did not read back as asked:", sum(b["luck"] != b["read"] for b in blocks))


def crashes(blocks):
    """Blocks cut off, by Luck, and how many hands or spins each had finished."""
    print("\nBlocks cut off before their END line (a crash, or the game stopped by hand), by the rounds they had finished")
    for (game, play, clamp, extra, luck), v in group(blocks, "game", "play", "clamp", "extra", "luck").items():
        cut = [b for b in v if b["end"] == "cut off"]
        at = " ".join(f"{k}:{n}" for k, n in sorted(Counter(len(b["rounds"]) for b in cut).items()))
        print(f"  {game} {play}, clamp {clamp:g}, traits and perks {extra}, Luck {luck:2}: {len(cut):3} of {len(v):3} starts" + (f"   after {at}" if at else ""))
    cut = [b for b in blocks if b["end"] == "cut off" and b["game"] == "blackjack"]
    if cut:
        print("  the last screen seen at blackjack:", dict(Counter({"Deal": "between two hands"}.get(b["screen"], "a hand just dealt") for b in cut)))


def main(paths):
    blocks = read(paths)
    checks(blocks)
    good, tests = [b for b in blocks if counts(b)], []
    for key, v in group(good, "game", "play", "clamp", "extra").items():
        print("\n{} {}, frame clamp {:g}, {} traits and perks".format(*key))
        cells = {}
        for (luck,), w in group(v, "luck").items():
            k, n = cells[luck] = won(w)
            nets = [r[0] for b in w for r in b["rounds"]]
            lo, hi = wilson(k, n)
            print(f"  Luck {luck:2}: {n:5} rounds, {k:5} won = {k / n:6.1%} [{lo:.1%}, {hi:.1%}], {sum(x == 0 for x in nets):4} pushes, net a round {sum(nets) / n:+.3f}")
        t = trend(cells) if len(cells) > 1 else None
        if t:
            print(f"  a point of Luck: {points(t)}, {small(t[3])}")
            if key[1] != "stay" and key[2:] == (3.0, 0):
                tests.append((t[3], f"{key[0]} {key[1]}"))
    if tests:
        print("\nThe planned tests")
        holm(tests)

    at5 = lambda game, clamp, extra: won([b for b in good if (b["game"], b["clamp"], b["extra"], b["luck"]) == (game, clamp, extra, 5) and b["play"] != "stay"])  # noqa: E731
    print("\nAt Luck 5, against the fast run without traits")
    for game in GAME.values():
        for name, clamp, extra in (("slower pace", 20.0 if game == "roulette" else 0.0, 0), ("18 traits and perks", 3.0, 18)):
            a, b = at5(game, clamp, extra), at5(game, 3.0, 0)
            if a[1] and b[1]:
                print(f"  {game}, {name}: {points(differ(a, b))}, {a[1]} and {b[1]} rounds")

    crashes(blocks)
    fast = [b for b in blocks if b["game"] == "blackjack" and b["clamp"] == 3 and not b["extra"] and b["luck"] == b["read"]]
    if any(len(b["rounds"]) > 19 for b in fast):
        print("\nBlackjack, hands 1 to 19 of every block, the ones cut off later too: no block was cut off before its 19th hand was over")
        for (play, luck), v in group(fast, "play", "luck").items():
            k, n = won(v, 19)
            lo, hi = wilson(k, n)
            print(f"  {play}, Luck {luck:2}: {n:5} hands, {k:4} won = {k / n:6.1%} [{lo:.1%}, {hi:.1%}]")

    print("\nThe status line's opening, as a share of all rounds")
    for (game, play, luck), v in group([b for b in good if b["clamp"] == 3 and not b["extra"]], "game", "play", "luck").items():
        rows = [r for b in v for r in b["rounds"]]
        lucky, unlucky = (sum(word in r[2] for r in rows) for word in ("feel lucky", "feel unlucky"))
        print(f"  {game} {play}, Luck {luck:2}: lucky {lucky / len(rows):5.1%}, unlucky {unlucky / len(rows):5.1%}")
    print("\nChips won or lost, bet 1")
    for (game, play), v in group([b for b in blocks if b["luck"] == b["read"]], "game", "play").items():
        print(f"  {game} {play}:", "  ".join(f"{x:+}: {n}" for x, n in sorted(Counter(r[0] for b in v for r in b["rounds"]).items())))


def early_bird(paths):
    """Luck 8 and 10, without and with the trait. Its bonus must show in Charisma; what Luck reads is a result."""
    blocks = read(paths)
    print("blocks", len(blocks), dict(Counter(b["end"] for b in blocks)))
    good = []
    for b in blocks:
        held, base, _, charisma, charisma_now, hour = b["special"]
        if b["end"] == "rounds" and base == b["luck"] and charisma_now - charisma == (2 if held else 0) and 6 <= hour < 12:
            good.append(b)
    print("blocks that count:", len(good))
    print("Luck read back:", dict(Counter((b["luck"], "with" if b["special"][0] else "without", b["read"]) for b in blocks)))
    arms = {key: won(v) for key, v in group([dict(b, held=bool(b["special"][0])) for b in good], "game", "luck", "held").items()}
    for (game, luck, held), (k, n) in arms.items():
        lo, hi = wilson(k, n)
        print(f"  {game}, Luck {luck:2} {'with' if held else 'without':7}: {n} rounds, {k:4} won = {k / n:.1%} [{lo:.1%}, {hi:.1%}]")
    rows = []
    for game in ("slots", "blackjack"):
        for luck in (10, 8):
            d = differ(arms[game, luck, True], arms[game, luck, False])
            rows.append((d[3], f"{game}, Luck {luck}, with minus without: {points(d)}"))
    holm(rows)
    crashes(blocks)


def repeat(paths):
    """The small run against the first one: six comparisons, and Luck 1 below 5 below 10."""
    blocks = read(paths)
    checks(blocks)
    # The blocks of 40 hands (plan "crashes") are there for the crash counts, not for the comparison.
    good = [b for b in blocks if counts(b) and not b["log"].startswith("luck_crashes") and b["clamp"] == 3]
    cells, rows = {}, []
    for (game, luck), v in group(good, "game", "luck").items():
        k, n = cells[game, luck] = won(v)
        lo, hi = wilson(k, n)
        print(f"  {game}, Luck {luck:2}: {n} rounds, {k} won = {k / n:.1%} [{lo:.1%}, {hi:.1%}]")
        if (game, luck) in FIRST:
            d = differ((k, n), FIRST[game, luck])
            rows.append((d[3], f"{game}, Luck {luck:2}, this run minus the first: {points(d)}"))
    print("against the first run")
    holm(rows)
    for game in ("slots", "blackjack"):
        if all((game, luck) in cells for luck in (1, 5, 10)):
            low, mid, high = (cells[game, luck][0] / cells[game, luck][1] for luck in (1, 5, 10))
            print(f"  {game}: Luck 1 below 5 below 10:", "yes" if low < mid < high else "NO")
    crashes(blocks)


if __name__ == "__main__":
    args = sys.argv[1:]
    mode = {"--early-bird": early_bird, "--repeat": repeat}.get(args[0] if args else "")
    if not args or (mode and not args[1:]):
        sys.exit(__doc__)
    mode(args[1:]) if mode else main(args)
