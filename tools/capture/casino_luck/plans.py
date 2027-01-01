"""The plans of the casino Luck measurement (docs/spec-notes/casino-luck.md §2).

Usage: python plans.py OUTDIR     (writes every plan as OUTDIR/NAME.json)

  full1, full3    the two halves of the main run, iFPSClamp=3 (about 28 times normal pace)
  full2, full4    speed check at normal pace (iFPSClamp=0): slots and blackjack at Luck 5
  full5           speed check for roulette, iFPSClamp=20, Luck 5
  eb1             Luck 8 and 10, without and with the Early Bird trait, iFPSClamp=3
  repeat          the small run for someone else to repeat: Luck 1, 5 and 10, iFPSClamp=3
  crashes         the same for the crashes: blackjack in blocks of 40 hands, iFPSClamp=3
  slots1-slots10  90,000 spins at Luck 1 to 10, to find the rule of the slots (casino-luck.md §5)
  slots11-slots13 27,000 spins at Luck 2 to 4 and 6 to 9, the test of that rule, written down before
  bj1-bj5         29,700 hands at bet 2, where a natural pays 3, a hand 2 and a doubled one 4
  bjcards1-bjcards4  6,264 hands at Luck 1, 5 and 10, a picture of each, iFPSClamp=6 or 10
  bjfinal1-bjfinal3  17,820 hands at Luck 1 to 10, the test of the blackjack rule (casino-luck.md §6),
                  written down before; stood on, doubled, or hit once and then stood on
  pay1            slots at bets of 2, 5 and 25, for the prizes
  nat1            540 hands at Luck 10 and bets of 3, 5 and 25, for what a natural pays there

The order of a plan is fixed by its seed: a cell's k-th block of n is placed at (k + a random
number) / n and the blocks are sorted by that, so every cell is spread evenly over the run.
"""
import json
import random
import sys
from pathlib import Path

PLAY = {"slots": "spin", "blackjack": "double", "roulette": "spin"}


def cell(game, luck, blocks, rounds=40, policy=None, every=1, seconds=240, **more):
    return dict(game=game, luck=luck, policy=policy or PLAY[game], every=every, rounds=rounds, seconds=seconds, speed=1, **more), blocks


def plan(name, cells, rng):
    spots = [((k + rng.random()) / n, i) for i, (_, n) in enumerate(cells) for k in range(n)]
    return {"name": "luck_" + name, "log_clicks": False, "cell": "TOPSCasino", "cells": [c for c, _ in cells], "order": [i for _, i in sorted(spots)]}


def half():
    """1,000 rounds a level at slots and blackjack, roulette mostly at Luck 1, 5 and 10, and Luck 5 with 18 traits and perks."""
    cells = [cell(g, l, 25) for g in ("slots", "blackjack") for l in range(1, 11)]
    cells += [cell("blackjack", l, n, policy="stay") for l, n in ((1, 13), (5, 12), (10, 13))]
    cells += [cell(g, 5, 25, extra="traits") for g in ("slots", "blackjack")]
    spins = {1: 14, 10: 14, 5: 6, **{l: 3 for l in (2, 3, 4, 6, 7, 8, 9)}}
    cells += [cell("roulette", l, n, 250, every=2) for l, n in sorted(spins.items())]
    return cells + [cell("roulette", 5, 5, 250, every=2, extra="traits")]


def slow():
    return [cell(g, 5, 10, 15, every=3) for g in ("slots", "blackjack")]


def early_bird():
    arms = [(10, "none"), (10, "earlybird"), (8, "none"), (8, "earlybird")]
    return [(dict(game=g, luck=l, extra=e, policy=PLAY[g], every=1, rounds=r, seconds=240, speed=1), n) for g, n, r in (("slots", 50, 40), ("blackjack", 112, 18)) for l, e in arms]


def plans():
    rng = random.Random(6600)
    out = [plan("full1", half(), rng), plan("full2", slow(), rng), plan("full3", half(), rng), plan("full4", slow(), rng),
           plan("full5", [cell("roulette", 5, 16, 125, every=2, seconds=400)], rng)]
    rng = random.Random(12767)
    # A short trial came first and drew from the same numbers.
    trial = [(c, 2) for c, _ in early_bird()]
    plan("trial", trial, rng)
    out.append(plan("eb1", early_bird(), rng))
    rng = random.Random(10495)
    # 18 hands a block: the crashes of the main run all came later in a block (README.md).
    out.append(plan("repeat", [cell("slots", l, 25) for l in (1, 5, 10)] + [cell("blackjack", l, 56, 18) for l in (1, 5, 10)], rng))
    out.append(plan("crashes", [cell("blackjack", l, 15) for l in (1, 5, 10)], rng))
    def slots(names, seed, cells):
        rng = random.Random(seed)
        out.extend(plan(f"slots{k}", cells, rng) for k in names)
        return rng

    every = [cell("slots", l, 6 if l < 6 else 12, 100) for l in range(1, 11)]
    slots(range(1, 6), 10500, every)
    slots(range(6, 11), 1050020261229, every)
    slots(range(11, 14), 110499, [cell("slots", l, 10 if l < 5 else 15, 100) for l in (2, 3, 4, 6, 7, 8, 9)])
    rng = random.Random(1050010499)
    hands = [cell("blackjack", l, 22, 18, "stay", min=2) for l in range(1, 11)] + [cell("blackjack", l, 11, 18, min=2) for l in range(1, 11)]
    out += [plan(f"bj{k}", hands, rng) for k in range(1, 6)]
    out.append(plan("pay1", [cell("slots", 10, n, 100, min=b) for b, n in ((2, 20), (5, 30), (25, 30))], rng))
    three = ("stay", "double", "hit1")
    rng = random.Random(6122926)
    # Two blocks hit to the end came first and drew from the same numbers.
    plan("bjhit", [cell("blackjack", l, 1, 18, "hit", min=2) for l in (1, 10)], rng)
    cards = [cell("blackjack", l, n, 18, w, min=2) for l, n in ((1, 12), (5, 5), (10, 12)) for w in three]
    out += [plan(f"bjcards{k}", cards, rng) | {"shots": [0], "pics": 4} for k in range(1, 5)]
    rng = random.Random(1229)
    out += [plan(f"bjfinal{k}", [cell("blackjack", l, 11, 18, w, min=2) for l in range(1, 11) for w in three], rng) for k in (1, 2, 3)]
    # Naturals at bets where half a chip is left over (blackjack.md §3).
    out.append(plan("nat1", [cell("blackjack", 10, 10, 18, "stay", min=b) for b in (3, 5, 25)], random.Random(10499)))
    return {p["name"][5:]: p for p in out}


if __name__ == "__main__":
    Path(sys.argv[1]).mkdir(parents=True, exist_ok=True)
    for name, p in plans().items():
        (Path(sys.argv[1]) / f"{name}.json").write_text(json.dumps(p, indent=1), encoding="utf-8")
        print(name, len(p["order"]), "blocks,", sum(p["cells"][i]["rounds"] for i in p["order"]), "rounds")
