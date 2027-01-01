"""Check player 2's log of the two-game run: a relayed shot takes DR off before DT, a relayed blast DT before DR.
Usage: python check.py <player 2's log>
Reads what the host sent (D) and what player 2 lost (X). The armor's DT comes from the shots at DR 0: D - X."""
import re
import sys

SENT = re.compile(r"co-op: .* hit this player for ([\d.]+) in the host's world")
LOST = re.compile(r"combat: .* hits the player for ([\d.]+), health")
BLAST = re.compile(r"combat: blast \S+ \(another game's\) on ")
SETDR = re.compile(r"(?:NVF_PLAY_TEST_CONSOLE: player\.setav DamageResist|DRCOOP DR) (\d+)", re.I)


def read(lines):
    """[kind, D, X, DR] for each hit, in order."""
    dr, sent, out = 0.0, [], []
    for line in lines:
        if m := SETDR.search(line):
            dr = float(m[1])
        elif m := SENT.search(line):
            sent.append(float(m[1]))
        elif (m := LOST.search(line)) and sent:
            out.append(["shot", sent.pop(0), float(m[1]), dr])
        elif BLAST.search(line) and out:
            out[-1][0] = "blast"
    return out, len(sent)


def dr_first(d, dt, dr):
    return max(d * (1 - dr / 100) - dt, 0.2 * d)


def dt_first(d, dt, dr):
    return max(d - dt, 0.2 * d) * (1 - dr / 100)


def main(path):
    hits, unpaired = read(open(path, encoding="utf-8", errors="replace"))
    dts = sorted(d - x for kind, d, x, dr in hits if kind == "shot" and dr == 0 and x > 0.21 * d)
    print(f"{len(hits)} hits, {unpaired} sent without a loss in the log")
    if not dts:
        print("NOT VALID: no shot above the minimum at DR 0, so the armor's DT isn't known")
        return 2
    dt = dts[len(dts) // 2]
    print(f"the armor's DT, from {len(dts)} shots at DR 0: {dt:.2f} (from {dts[0]:.2f} to {dts[-1]:.2f})")
    score = {}
    for kind, d, x, dr in hits:
        a, b = dr_first(d, dt, dr), dt_first(d, dt, dr)
        fits = "both" if abs(a - x) < 0.2 and abs(b - x) < 0.2 else "DR first" if abs(a - x) < 0.2 else "DT first" if abs(b - x) < 0.2 else "NEITHER"
        print(f"{kind}, DR {dr:g}: sent {d:.1f}, lost {x:.1f} | DR first {a:.2f}, DT first {b:.2f} | {fits}")
        if dr:
            score.setdefault(kind, []).append(fits)
    ok = all("NEITHER" not in v for v in score.values())
    for kind, want in (("shot", "DR first"), ("blast", "DT first")):
        got = score.get(kind, [])
        good = got.count(want) and all(f in (want, "both") for f in got)
        ok = ok and bool(good)
        print(f"{kind}s with DR: {len(got)}, {got.count(want)} fit only '{want}': {'PASS' if good else 'FAIL or too few'}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
