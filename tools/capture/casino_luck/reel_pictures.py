"""Reads what the three reels show from the pictures of slot spins, into a table.

Usage: python -I reel_pictures.py TRIAL OUT.csv BATCH_FOLDER...
       python -I reel_pictures.py --unnamed TRIAL     (how many different windows each reel has)

TRIAL holds the 105 whole pictures (800 x 600) of the plan `reeltrial`: they give the looks to compare
with. A BATCH_FOLDER holds the crops of the plan `reels1`, `reels2` or `reels4` and their index.csv
(pack_reels.py). The pictures hold the game's art and are not in the repository.

How a picture is read: a reel stands still at one of 14 places, so its window has 14 looks. In the
trial's pictures the windows of each reel are sorted into looks by the mean difference of their pixels.
14, 14 and 13 came up (the third reel's blank above the bell did not), in the order LOOKS, where a
person named each once by looking at it. A window of a batch gets the name of the look nearest to it: a
symbol when that lies on the payline, "-X" when the line between two symbols does, and with a "?"
when it is near none. The prize is not used, so slots_payouts.py can set the two beside each other.
Needs numpy and Pillow.
"""
import csv
import re
import sys
from pathlib import Path

import numpy as np
from PIL import Image

# Each reel's window in the whole picture, and the part of its height round the payline.
REELS, TOP, BOTTOM, LINE = ((302, 357), (372, 430), (443, 500)), 108, 222, slice(45, 69)
# C cherries, O orange, G grapes, B BAR, 7 seven, b bell, L lemon; "-X" the blank above the X.
LOOKS = (
    "L C B G -C O -O -G -B 7 -7 b -b -L".split(),
    "-b -B G -7 O -O -C -L -G 7 b L C B".split(),
    "O C b -7 7 -B -C -G -L G -O L B".split(),
)


def windows(path, left=0, top=0):
    im = np.asarray(Image.open(path).convert("RGB"), np.int16)[TOP - top:BOTTOM - top]
    return [im[:, a - left:b - left] for a, b in REELS]


def looks(pictures, near=5):
    """The different looks of each reel, in the order they first come."""
    found = ([], [], [])
    for path in pictures:
        for seen, w in zip(found, windows(path)):
            if all(np.abs(w - x).mean() > near for x in seen):
                seen.append(w)
    return found


def trial_looks(folder):
    n = len(list(Path(folder).glob("ScreenShot*.jpg")))
    return looks(Path(folder) / f"ScreenShot{i}.jpg" for i in range(n))


def read(window, seen, names):
    """The reel's place by its name, and "?" with the payline's symbol when it is at none of them."""
    whole = [np.abs(window - x).mean() for x in seen]
    if min(whole) < 6:
        return names[int(np.argmin(whole))]
    line = [np.abs(window[LINE] - x[LINE]).mean() for x in seen]
    return "?" + names[int(np.argmin(line))][0]


def main(trial, out, *batches):
    seen = trial_looks(trial)
    assert [len(s) for s in seen] == [len(n) for n in LOOKS], [len(s) for s in seen]
    rows = []
    for folder in map(Path, batches):
        with open(folder / "index.csv", newline="") as f:
            for r in csv.DictReader(f):
                if r["machine_visible"] != "1":
                    continue
                stops = [read(w, s, n) for w, s, n in zip(windows(folder / r["picture"], 290, 100), seen, LOOKS)]
                line = r["result_line"].split("|")
                won = re.search(r"win (\d+)", line[8])
                rows.append([folder.name, line[3], r["picture"], "".join(s.lstrip("?")[0] for s in stops), int(won[1]) if won else 0, int(line[6]), *stops])
    with open(out, "w", newline="") as f:
        csv.writer(f).writerows([["batch", "block", "picture", "reels", "prize", "bet", "stop1", "stop2", "stop3"]] + rows)
    print(f"{len(rows)} pictures read, {sum('?' in s for r in rows for s in r[6:])} of {3 * len(rows)} reels at no known place")


if __name__ == "__main__":
    if sys.argv[1] == "--unnamed":
        print("different looks of the three reels:", [len(s) for s in trial_looks(sys.argv[2])])
    else:
        main(*sys.argv[1:])
