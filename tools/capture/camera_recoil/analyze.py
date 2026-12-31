"""Per gun: did a shot move the aim, and how far did the picture turn. Usage: python analyze.py LOG [LOG ...]

Reads the logs of make_scripts.py (what a log holds is in its first comment). Standard library only.
Aim: how far the player's pitch and heading moved over the frames from before the first shot to the rest
after the last. Nod: how far the camera turned up, down and aside, from where the point ahead is drawn,
until a reload plays (animation action 9 or 17). Reload: the same from then on. A turn of a degrees moves the point by f * tan(a), less the aim's own turn, and f comes from
the script's own turn of 1 degree up at the end of the case, or from the first case fired from the hip if a reload spoiled that turn.
"-": not read (third person, the idle camera, or no reload).
"""
import math
import sys
from collections import defaultdict
from pathlib import Path

RELOADS = (9, 17)
ASPECT = 4 / 3  # the projection's, from the sway: heading and the point's x agree with this one
COLUMNS = "gun|view|aimed|shots|pitch moved|heading moved|1 degree is|nod up|nod down|nod aside|reload up|reload down|shooter moved, units"


def read(path):
    """The cases of a log in order: {"case": fields, "rows": frames, "shots": n, "place": positions}."""
    cases, last = {}, defaultdict(list)
    for line in Path(path).read_text("latin-1").splitlines():
        f = line.strip().split("|")
        if f[0] == "CASE":
            cases[int(f[3])] = {"case": f, "rows": [], "shots": 0, "calls": 0, "place": []}
        elif f[0] == "T" and int(f[3]) in cases:
            last = cases[int(f[3])]
            last["rows"].append([float(x) for x in f[1:]])
        elif f[0] == "P" and cases:
            last["place"].append((int(f[1]), [float(x) for x in f[6:9]]))
        elif f[0] == "SHOT" and int(f[3]) in cases:
            cases[int(f[3])]["shots"] += 1
        elif f[0] == "CALL" and int(f[3]) in cases:
            cases[int(f[3])]["calls"] += 1
    return [cases[k] for k in sorted(cases)]


def span(values):
    return max(values) - min(values) if values else float("nan")


def signed(heading):
    """0 to 360 as -180 to 180: a scope's sway goes round north."""
    return (heading + 180) % 360 - 180


def scale(rows):
    """f in picture heights, from the script's own turn; None if a reload spoiled it."""
    after = [r for r in rows if r[3] == 71]
    if not after or any(r[11] in RELOADS for r in after):
        return None
    turn = math.radians(-after[-1][5])
    f = (after[-1][8] - 0.5) / math.tan(turn) if turn > 1e-3 else 0
    return f if f > 0 else None


def turns(rows, f):
    """Up, down and aside, degrees, of the camera against the aim of the same frame."""
    up = [math.degrees(math.atan((r[8] - 0.5) / f)) + r[5] for r in rows]
    aside = [abs(math.degrees(math.atan((r[7] - 0.5) * ASPECT / f)) + signed(r[6])) for r in rows]
    return max(0.0, *up), max(0.0, *(-x for x in up)), max(aside)


def beyond_sway(rows, periods):
    """The sway's period, s, of `periods` (hundredths) and the most the aim differs from its place one period before, degrees."""
    times = [r[1] for r in rows]

    def differ(period):
        out, i = [], 0
        for r in rows:
            while i + 1 < len(rows) and times[i + 1] <= r[1] - period:
                i += 1
            if times[i] <= r[1] - period:
                out.append(max(abs(r[5] - rows[i][5]), abs(signed(r[6] - rows[i][6]))))
        return out
    tried = [(sum(d) / len(d), k / 100, max(d)) for k in periods if len(d := differ(k / 100)) > 20]
    return min(tried)[1:] if tried else (float("nan"), float("nan"))


def report(path):
    cases = read(path)
    scales = [scale(c["rows"]) for c in cases]
    hip = next((f for c, f in zip(cases, scales) if f and c["case"][6] == "0"), None)
    # The sway's period, from the longest case that has any: a short one holds less than two.
    fired_of = lambda c: [r for r in c["rows"] if r[3] in (4, 5, 6, 61)]
    swaying = [f for f in map(fired_of, cases) if span([r[5] for r in f]) > 0.001 and f[-1][1] - f[0][1] > 7]
    period = round(beyond_sway(max(swaying, key=len), range(200, 601, 2))[0] * 100) if swaying else None
    out, shots = [f"== {Path(path).name}", COLUMNS], 0
    for c, own in zip(cases, scales):
        head, rows = c["case"], c["rows"]
        f = own or (hip if head[6] == "0" else None)
        fired = fired_of(c)
        n = c["shots"] or c["calls"]
        shots += n
        text = ["-"] * 5
        # The point stays near the middle while the camera only nods; the idle camera takes it anywhere.
        near = f and all(abs(r[7] - 0.5) < 0.1 for r in fired)
        if near and head[5] == "1":
            first = next((i for i, r in enumerate(fired) if r[11] in RELOADS), len(fired))
            text = [f"{round(x, 2) + 0:.2f}" for x in turns(fired[:first], f)]
            if fired[first:]:
                text += [f"{round(x, 2) + 0:.2f}" for x in turns(fired[first:], f)[:2]]
            else:
                text += ["-", "-"]
        frames = {int(r[0]) for r in fired}
        place = [p for k, p in c["place"] if k in frames]
        moved = f"{max(span([p[i] for p in place]) for i in range(3)):.1f}" if place else "-"
        out.append("|".join([head[4], head[5], head[6], str(n), f"{span([r[5] for r in fired]):.5f}", f"{span([signed(r[6]) for r in fired]):.5f}",
                             f"{f * math.tan(math.radians(1)):.5f}" if near else "-", *text, moved]))
        if period and span([r[5] for r in fired]) > 0.001:
            most = beyond_sway(fired, [period])[1]
            before = [r for r in fired if r[3] == 4]
            out.append(f"  the aim sways, period {period / 100:.2f} s; over the shots it is at most {most:.3f} degrees from where it was a period before; pitch moved before the first shot {span([r[5] for r in before]):.5f}")
    out.append(f"shots: {shots}")
    return out


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    for p in sys.argv[1:]:
        print("\n".join(report(p)))
