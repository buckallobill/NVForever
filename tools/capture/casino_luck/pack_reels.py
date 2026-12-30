"""Matches the pictures of the reels to the spins they show, and packs the crops (Windows).

Usage: python -I pack_reels.py RESULT_FOLDER LOG

RESULT_FOLDER holds one run: `pictures/ScreenShot0.bmp` ... as the game's own picture key wrote
them (800 x 600, with their file times kept) and `LuckDriver.log`, in which the plugin that pressed
the key noted when (milliseconds since 1970) and the scripts' last OBS line at that moment, split
by tabs. LOG is the scripts' log of the run. It writes NAME-pictures.zip there: the crops, which hold
the game's art and stay private, and index.csv, a line for each picture. It deletes nothing.

- Matching: the first key presses can be lost before the window is in front, so the pictures start
  some presses late. The right number of lost presses is the one that makes the delay from key press
  to saved picture the same for all pictures.
- Check: the chip count shown in the picture must look the same whenever the log says the same number.

The runs of 2026-12-29 were packed by this code; since then only the paths became arguments and the
last lines, a part of the check that compared one number with the next, were left out.
"""
import collections
import csv
import io
import statistics as S
import sys
import zipfile
from pathlib import Path


def best_shift(saved, pressed):
    """How many presses were lost before the first picture: (mean spread of the delays, shift)."""
    def spread(k):
        x = [s - pressed[i + k] for i, s in enumerate(saved)]
        m = S.median(x)
        return S.mean(abs(v - m) for v in x), k
    return min(spread(k) for k in range(len(pressed) - len(saved) + 1))


def main(folder, log):
    from PIL import Image
    folder, name = Path(folder), Path(folder).name
    lines = [l.rstrip("\n").split("\t") for l in open(folder / "LuckDriver.log")]
    presses = [(float(l[0]), l[2]) for l in lines if len(l) > 2 and l[2].startswith("OBS|")]
    results = [l.strip() for l in open(log) if l.startswith("OBS|") and l.split("|")[9] == "1"]
    paths = [folder / "pictures" / f"ScreenShot{i}.bmp" for i in range(len(list((folder / "pictures").iterdir())))]
    saved = [p.stat().st_mtime * 1000 for p in paths]
    _, k = best_shift(saved, [t for t, _ in presses])
    usual = S.median(t - presses[i + k][0] for i, t in enumerate(saved))
    rows, masks = [], collections.defaultdict(list)
    with zipfile.ZipFile(folder / f"{name}-pictures.zip", "w", zipfile.ZIP_STORED) as z:
        for i, path in enumerate(paths):
            im = Image.open(path).convert("RGB")
            assert im.size == (800, 600)
            out = io.BytesIO()
            im.crop((290, 100, 510, 230)).save(out, "JPEG", quality=95)
            z.writestr(f"{name}/ScreenShot{i}.jpg", out.getvalue())
            # The machine is on the screen when the frame between the reels is red.
            px = im.load()
            red = [px[x, y] for x in (366, 437) for y in range(120, 210, 6)]
            machine = S.mean(p[0] for p in red) > 2 * S.mean(p[1] for p in red)
            at, line = presses[i + k]
            if machine:
                count = im.crop((190, 514, 246, 534))
                masks[line.split("|")[5]].append(bytes(p[0] > 200 and p[0] - p[2] > 90 for p in (count.getpixel((x, y)) for y in range(20) for x in range(56))))
            rows.append([f"ScreenShot{i}.jpg", i + k, round(saved[i] - at - usual, 1), int(machine), line])
        s = io.StringIO()
        w = csv.writer(s)
        w.writerow(["picture", "spin_number_from_0", "delay_minus_usual_ms", "machine_visible", "result_line"])
        w.writerows(rows)
        z.writestr(f"{name}/index.csv", s.getvalue())
    bad = 0
    for shown in masks.values():
        usual_look = collections.Counter(shown).most_common(1)[0][0]
        bad += sum(sum(a != b for a, b in zip(m, usual_look)) > 12 for m in shown)
    print(f"{name}: {len(paths)} pictures, {len(presses)} key presses, all results pressed for: {[l for _, l in presses] == results}")
    print(f"pictures start at spin {k}; without the machine {len(rows) - sum(map(len, masks.values()))}; chip counts that look wrong {bad}")


if __name__ == "__main__":
    main(*sys.argv[1:3])
