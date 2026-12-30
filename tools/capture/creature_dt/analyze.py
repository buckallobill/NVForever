"""Read creaturedt.log (make_scripts.py writes it) and print every hit beside the rule.

Usage: python analyze.py LOG [LOG ...]

The rule, before the body part and difficulty: max(D x (1 - DR) - DT, 0.2 x D), D doubled on a critical (a creature's own
attack). D is the damage make_scripts.py gives, measured at DT 0, DR 0. With DR above 0 the other order, max((D - DT) x (1 - DR), 0.2 x D), is printed too.
A blow is the start of an attack; it landed when a hit follows before the next blow. The pace is the time from one attack's start
to the next one's, whether they hit or not. The second line counts only two blows in a row that both hit: it runs long for a
creature that often misses the quick second blow of a pair (the green gecko), so don't compare creatures by it. Averages, since some creatures strike in bursts with pauses between.
A case that measured nothing, or not what its name says, is marked NOT VALID with the reason.
"""
import statistics as st
import sys
from pathlib import Path

ECHO = ("RUN", "JIP", "CHECK", "AGAIN", "QUIET", "FAIL", "DONE")   # the way to the runway and the items kept stay in the log
FACTOR = {2: 1, 3: 1.5, 4: 2}   # difficulty: Normal, Hard, Very Hard


def rule(d, dt, dr=0):
    """Loss before body part and difficulty, DR first."""
    return max(d * (1 - dr / 100) - dt, 0.2 * d)


def dt_first(d, dt, dr):
    return max((d - dt) * (1 - dr / 100), 0.2 * d)


def rows(path):
    for line in Path(path).read_text(encoding="latin-1").splitlines():
        p = line.strip().split("|")
        if len(p) > 1:
            yield p[0], p[1:]


def read(path):
    """The cases of a log, each with its hits and blows, and the lines to show as they are."""
    cases, shown = {}, []
    for k, p in rows(path):
        if k in ECHO:
            shown.append(" ".join([k, *p]))
            if k == "QUIET" and int(p[1]) in cases:
                cases[int(p[1])]["quiet"] = True
        elif k == "CASE":
            cases[int(p[1])] = dict(name=p[2], d=float(p[3]), dif=int(float(p[4])), worn=int(float(p[5])), hits=[], small=[], blows=[], steps={0}, quiet=False)
        elif k == "HIT":
            c = cases[int(p[1])]
            last = dict(t=float(p[0]), step=int(p[2]), dt=float(p[3]), dr=float(p[4]), lost=float(p[5]), crit=0, body=0.0, head=0.0, part=0)
            c["hits" if last["lost"] >= 2 else "small"].append(last)
        elif k == "MORE":
            last.update(zip(("crit", "jip", "body", "head", "part"), map(float, p)))
        elif k == "STEP":
            cases[int(p[1])]["steps"].add(int(p[2]))
        elif k == "BLOW":
            cases[int(p[1])]["blows"].append(dict(t=float(p[0]), far=float(p[3]), clock=float(p[6]) if len(p) > 6 else None))
    return cases, shown


def not_valid(c):
    """Why the case is no measurement of what its name says; None if it is one."""
    h = c["hits"]
    if not h:
        return "no hit"
    if c["quiet"]:
        return "cut short, no blow for 15 s"
    empty = sorted(c["steps"] - {x["step"] for x in h})
    if empty:
        return f"no hit at DT step {', '.join(map(str, empty))} (the first is 0)"
    if c["worn"] and c["d"] and all(x["dr"] == 0 and abs(x["lost"] - c["d"] * (2 if x["crit"] else 1) * FACTOR[c["dif"]]) < .01 and x["body"] == h[0]["body"] for x in h):
        return "the armor worn gave no DT and did not wear"
    return None


def gaps(c):
    """Between two blows in a row: real seconds, seconds of the game's clock (none in the first version's logs), both hit. And the blows that missed."""
    w = c["blows"]
    ends = [x["t"] for x in w[1:]] + [float("inf")]
    landed = [any(x["t"] <= h["t"] < e for h in c["hits"]) for x, e in zip(w, ends)]
    pairs = list(zip(w, w[1:]))
    return ([y["t"] - x["t"] for x, y in pairs], [y["clock"] - x["clock"] for x, y in pairs if x["clock"] is not None], [a and b for a, b in zip(landed, landed[1:])],
            [round(x["far"]) for x, a in zip(w, landed) if not a])


def spread(v):
    return f"average {st.mean(v):.2f} s, median {st.median(v):.2f} ({min(v):.2f}-{max(v):.2f})"


def report(c):
    h = c["hits"]
    print(f"\n{c['name']}: damage {format(c['d'], 'g') if c['d'] else 'not given'}, {len(h)} hits, {len(c['blows'])} blows")
    if not_valid(c):
        print(f"  NOT VALID: {not_valid(c)}")
    guns = c["name"].startswith("gun ")
    real, clock, both, missed = ([], [], [], []) if guns else gaps(c)   # shots come in bursts: no pace to read
    if clock:
        print(f"  pace by the game's clock, {len(clock)} gaps: {spread(clock)}")
    if real:
        print(f"  pace in real time, {len(real)} gaps: {spread(real)}" + (f"; the clock ran {sum(clock) / sum(real):.2f} times as fast" if clock else ""))
    hits_only = [x for x, b in zip(clock or real, both) if b]
    if missed and hits_only:
        print(f"  only between two blows that both hit, {len(hits_only)} gaps: average {st.mean(hits_only):.2f} s")
    if missed:
        print(f"  blows without a hit, at distance: {missed}")
    if c["small"]:
        print(f"  {len(c['small'])} losses under 2 left out, {sum(x['lost'] for x in c['small']):.2f} Health in all (not looked into)")
    if guns:
        for key in sorted({(x["dt"], x["part"], x["crit"]) for x in h}):
            got = [round(x["lost"], 2) for x in h if (x["dt"], x["part"], x["crit"]) == key]
            print(f"  DR {h[0]['dr']:g} DT {key[0]:g} part {key[1]:g}{' critical' if key[2] else ''}: {got}")
        return
    if c["worn"]:
        old = None
        for x in h:
            wear = "" if old is None else f", worn by {old['body'] - x['body']:.2f} and {old['head'] - x['head']:.2f}"
            fits = c["d"] * (2 if x["crit"] else 1) * (1 - x["dr"] / 100) - x["lost"] / FACTOR[c["dif"]]
            print(f"  t {x['t']:.1f} lost {x['lost']:.2f}{' critical' if x['crit'] else ''}, DT read {x['dt']:g}, DR {x['dr']:g}, DT that fits {fits:.2f}, body {x['body']:.2f}, head {x['head']:.2f}{wear}")
            old = x
        return
    f = FACTOR[c["dif"]]
    for dt, crit in sorted({(x["dt"], x["crit"]) for x in h}):
        got = [x for x in h if (x["dt"], x["crit"]) == (dt, crit)]
        d, dr = c["d"] * (2 if crit else 1), got[0]["dr"]
        want = f"rule {rule(d, dt, dr) * f:.2f}"
        if dr:
            want += f" (DT first {dt_first(d, dt, dr) * f:.2f}; if DR also cut the minimum {max(d * (1 - dr / 100) - dt, 0.2 * d * (1 - dr / 100)) * f:.2f})"
        if f != 1:
            want += f" (difficulty before armor {rule(d * f, dt, dr):.2f})"
        print(f"  DT {dt:g}{f' DR {dr:g}' if dr else ''}{' critical' if crit else ''}: lost {sorted({round(x['lost'], 2) for x in got})} on {len(got)} | {want}")


def main(paths):
    for path in paths:
        cases, shown = read(path)
        print("==", Path(path).name)
        print("\n".join(shown))
        if not any(c["hits"] for c in cases.values()):
            print("NO HITS: this log measured nothing")
        for c in cases.values():
            report(c)


if __name__ == "__main__":
    main(sys.argv[1:] or sys.exit(__doc__))
