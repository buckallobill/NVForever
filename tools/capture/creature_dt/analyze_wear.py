"""Set the condition the player's armor loses at each hit against the two rules of combat-rules.md 10.2.

Usage: python analyze_wear.py LOG [LOG ...]        (jobs worn, wear, wear2, wear3)

plain          0.35 x max(0, D - max(L, DT + 0.2 x D))
jip defaults   0.35 x ((1 - DR) x min(DT, max(D - DT, 0.2 x D)) + DR x 0.2 x D)

D is the damage before armor with the critical's, L the Health lost before difficulty and body part, with DR taken first.
A hit on the head (part 1) wears the helmet, any other the body armor. Each line: the hits alike, what they took off, both rules.
"""
import sys
from pathlib import Path

GUN, GUN_CRIT, SHARE = 16.06, 22.0, 0.35   # the 10mm Pistol's hit at DT 0, DR 0, and its critical's addition, both from the guns run
BODY, HEAD = 649.35, 99.9                  # condition read when put on at 100% (counts/original-full-2.txt)
# Below that, so much for each percent: worked out from the readings at 30% there, 195.00 and 30.00. That makes 650 and 100 in full. The readings
# at 10, 20, 40 and 60% (original-wear, original-worn), taken after the first hit, fit it.
BODY_EACH, HEAD_EACH = 195.00 / 30, 30.00 / 30


def lost(d, dt, r):
    return max(d * (1 - r) - dt, 0.2 * d)


def plain(d, dt, r):
    return SHARE * max(0.0, d - max(lost(d, dt, r), dt + 0.2 * d))


def jip(d, dt, r):
    return SHARE * ((1 - r) * min(dt, max(d - dt, 0.2 * d)) + r * 0.2 * d)


def read(path):
    """The hits alike: (case, name, D, DT, DR, critical, part) -> [(Health lost, body armor's loss, helmet's)]. And lines to show."""
    case, hit, body, head, seen, shown = {}, None, {}, {}, {}, []
    for line in Path(path).read_text(encoding="latin-1").splitlines():
        p = line.strip().split("|")
        if p[0] in ("RUN", "JIP", "FAIL", "QUIET", "DONE"):
            shown.append(" ".join(p))
        elif p[0] == "CASE":
            b, condition = p[2], float(p[7])
            case[b] = p[3], float(p[4])
            body[b], head[b] = (BODY, HEAD) if condition == 100 else (BODY_EACH * condition, HEAD_EACH * condition)
        elif p[0] == "HIT":
            hit = p
        elif p[0] == "MORE" and hit and float(hit[6]) >= 2:
            b, crit = hit[2], float(p[1])
            name, d = case[b]
            d = GUN + crit * GUN_CRIT if name.startswith("gun") else d * (1 + crit)
            key = b, name, d, float(hit[4]), float(hit[5]) / 100, crit, p[5] if len(p) > 5 else "not logged"
            now = float(p[3]), float(p[4])
            seen.setdefault(key, []).append((float(hit[6]), round(body[b] - now[0], 3), round(head[b] - now[1], 3)))
            body[b], head[b] = now
    return seen, shown


def main(paths):
    for path in paths:
        seen, shown = read(path)
        print("==", Path(path).name)
        print("\n".join(shown))
        for (_, name, d, dt, r, crit, part), hits in seen.items():
            rules = {"plain": plain(d, dt, r), "jip defaults": jip(d, dt, r)}
            got = sorted({h[2 if part == "1" else 1] for h in hits})
            fits = [n for n, e in rules.items() if all(abs(x - e) < 0.02 for x in got)]
            print(f"{name}: D {d:g}{' critical' if crit else ''}, DT {dt:g}, DR {100 * r:g}, part {part}, {len(hits)} hits, Health {sorted({h[0] for h in hits})}, "
                  f"wear {got} | plain {rules['plain']:.3f}, jip defaults {rules['jip defaults']:.3f} | fits {', '.join(fits) or 'NONE'}")


if __name__ == "__main__":
    main(sys.argv[1:] or sys.exit(__doc__))
