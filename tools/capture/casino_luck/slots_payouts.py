"""What the original's slot machine pays (docs/spec-notes/slots.md §3).

Usage: python slots_payouts.py LOG... [--reels TABLE.csv]

The logs are those of slots plans; TABLE.csv is what reel_pictures.py read. Prints, for each bet,
how often each prize came and whether the chips moved by it, the chips a chip bet brings back at
each Luck beside the rule of casino-luck.md §5 with these prizes, and what the reels showed for each prize.
"""
import collections
import csv
import re
import sys

import slots_rule

THREES = {"b": ("bells", 10), "B": ("BARs", 20), "7": ("sevens", 30), "L": ("lemons", 40), "G": ("grapes", 60), "O": ("oranges", 100), "C": ("cherries", 10)}
CHERRIES = (0, 2, 5, 10)
# The losing pictures of these batches were taken too late, with the reels turning again.
LATE = ("w-reels1", "w-reels2")


def spins(lines):
    """(Luck, bet, what the line says was won or lost, how far the chips moved, "You feel lucky.") of each spin."""
    luck = shown = before = None
    for line in lines:
        p = line.strip().split("|")
        if p[0] == "BLK":
            luck, shown, before = int(p[6]), None, None
        elif p[0] == "OBS" and len(p) > 9:
            said = re.search(r"(win|lose) (\d+)", p[8])
            if p[9] == "1" and shown == "0" and said:
                yield luck, int(p[6]), int(said[2]) * (1 if said[1] == "win" else -1), int(p[5]) - before, "lucky" in p[8]
            shown, before = p[9], int(p[5])


def back(luck):
    """The chips a chip bet brings back by the rule, each symbol's three as likely."""
    lost, one, one_lucky, two, three, three_lucky = slots_rule.rule(luck)
    mean = sum(pays for _, pays in THREES.values()) / len(THREES)
    return 1 - lost + 2 * (one + one_lucky) + 5 * two + mean * (three + three_lucky)


def prize(reels):
    """What the reels ought to pay, times the bet."""
    if len(set(reels)) == 1 and reels[0] in THREES:
        return THREES[reels[0]][1]
    return CHERRIES[reels.count("C")]


def by_logs(paths):
    prizes, change, off = collections.defaultdict(collections.Counter), collections.defaultdict(list), 0
    threes = collections.defaultdict(collections.Counter)
    for path in paths:
        with open(path, encoding="utf-8") as f:
            for luck, bet, said, moved, lucky in spins(f):
                prizes[bet][said / bet] += 1
                change[luck].append(moved / bet)
                off += said != moved
                if said / bet > 5:
                    threes[lucky][said // bet] += 1
    n = sum(map(len, change.values()))
    print(f"{n} spins; the chips moved by another number than the line said in {off}")
    print("times the bet, on top of it (-1: the bet lost):")
    for bet, c in sorted(prizes.items()):
        print(f"  bet {bet:2}: {sum(c.values())} spins:", ", ".join(f"{k:+g} {v}" for k, v in sorted(c.items())))
    for lucky, c in sorted(threes.items()):
        mean = sum(k * v for k, v in c.items()) / sum(c.values())
        print(f"three alike {'with' if lucky else 'without'} \"You feel lucky.\": {sum(c.values())}, mean prize {mean:.1f}:", ", ".join(f"{k} {v}" for k, v in sorted(c.items())))
    print("chips brought back for each chip bet (95%), and by the rule:")
    for luck, x in sorted(change.items()):
        mean = sum(x) / len(x)
        sd = (sum((v - mean) ** 2 for v in x) / len(x)) ** .5
        print(f"  Luck {luck:2}: {len(x)} spins, {1 + mean:.2f} +- {1.96 * sd / len(x) ** .5:.2f}, rule {back(luck):.2f}")


def by_reels(path):
    threes, cherries, agree, n = collections.Counter(), collections.Counter(), 0, 0
    with open(path, newline="") as f:
        for r in csv.DictReader(f):
            reels, won = r["reels"], int(r["prize"]) // int(r["bet"])
            if not won and r["batch"] in LATE:
                continue
            n, agree = n + 1, agree + (won == prize(reels))
            if len(set(reels)) == 1 and reels != "---":
                threes[reels[0], won] += 1
            elif "C" in reels:
                cherries["".join("C" if x == "C" else "." for x in reels), won] += 1
    print(f"pictures: {n}, on {agree} the reels show what was paid by the table below, on {n - agree} not")
    for (s, won), k in sorted(threes.items(), key=lambda x: (x[0][1], x[0][0])):
        print(f"  three {THREES[s][0]}: paid {won} {k} times")
    print("cherries (C) on the left, middle and right reel:")
    for (where, won), k in sorted(cherries.items(), key=lambda x: (x[0][0].count("C"), x[0])):
        print(f"  {where}: paid {won} {k} times")


def main(args):
    reels = None
    if "--reels" in args:
        i = args.index("--reels")
        reels, args = args[i + 1], args[:i] + args[i + 2:]
    if args:
        by_logs(args)
    if reels:
        by_reels(reels)


if __name__ == "__main__":
    main(sys.argv[1:])
