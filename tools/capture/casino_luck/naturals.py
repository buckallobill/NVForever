"""What a natural does at the original's blackjack table (docs/spec-notes/blackjack.md §3).

Usage: python naturals.py LOG... [--cards TABLE.csv]

The logs are those of blackjack plans (plans.py). TABLE.csv has a row for each picture of a table at
the end of a hand: way (stay, double, hit1), line (the menu's), player and dealer (the cards' values,
an ace 1, separated by spaces, in the order they lie on the table). Prints, for each bet and way to
play, how often each result came and how often a doubling player lost the plain bet only, and from the
table how many cards the player held when the dealer had a natural. Standard library only.
"""
import collections
import csv
import sys

import analyze


def by_logs(blocks):
    seen, off = collections.defaultdict(collections.Counter), 0
    for b in blocks:
        if b["game"] == "blackjack" and analyze.counts(b):
            for net, moved, _ in b["rounds"]:
                seen[b["bet"], b["play"]][net] += 1
                off += net != moved
    print("hands whose line and chips disagree:", off)
    for (bet, way), c in sorted(seen.items()):
        n = sum(c.values())
        print(f"bet {bet}, {way}: {n} hands:", ", ".join(f"{k:+} {v}" for k, v in sorted(c.items())))
        if way == "double":
            print(f"  lost the bet undoubled: {c[-bet]} ({c[-bet] / n:.1%})")
        # A win of anything but the bet, or twice the bet doubled, is a natural.
        for k, v in sorted(c.items()):
            if k > 0 and k not in ((2 * bet,) if way == "double" else (bet,)):
                print(f"  naturals: {v}, each {k:+} ({k / bet:g} times the bet)")


def natural(cards):
    return sorted(cards) == [1, 10]


def by_cards(path):
    held, lines, order, n = collections.Counter(), collections.Counter(), collections.Counter(), 0
    with open(path, newline="") as f:
        for r in csv.DictReader(f):
            p, d = ([int(x) for x in r[k].split()] for k in ("player", "dealer"))
            n += 1
            who = "both" if natural(p) and natural(d) else "dealer" if natural(d) else "player" if natural(p) else "nobody"
            held[who, r["way"], len(p)] += 1
            if who != "nobody":
                lines[who, r["way"], r["line"]] += 1
            if who == "dealer":
                order["ace first" if d[0] == 1 else "ten-card first"] += 1
    print(f"\n{n} pictures of the end of a hand; who had a natural, the way played, the cards the player held:")
    for (who, way, k), v in sorted(held.items()):
        print(f"  {who}, {way}: {k} cards {v}")
    print("the dealer's natural alone:", ", ".join(f"{k} {v}" for k, v in sorted(order.items())))
    print("the line of the hands with a natural:")
    for (who, way, line), v in sorted(lines.items()):
        print(f"  {who}, {way}: {line!r} {v}")


def main(args):
    table = args.pop(args.index("--cards") + 1) if "--cards" in args else None
    by_logs(analyze.read([a for a in args if a != "--cards"]))
    if table:
        by_cards(table)


if __name__ == "__main__":
    main(sys.argv[1:])
