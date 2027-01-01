"""Do the original game's console toggles survive a load, a save with a restart, and the
main menu? Runs Fallout: New Vegas once per job and keeps what its console prints.

How it reads a toggle: a toggle prints its new state when typed. Typed again after a load, it
prints the opposite state if the load kept it, and the same state if the load put it back.

Needs a separate test copy of the game with xNVSE, one test save, and the driver plugin in
../luck_driver, which runs the lines of LuckDriver.in.txt in the console, in order. Its own lines:
    !wait N   wait N frames        !quit   leave the game
Commands print only while the console is open, and `scof "file"` copies what they print. The
console key (scan code 41) opens it, and keys only reach a window that is in front: leave the
PC alone during a job. A plain `load` typed in an open console leaves it open.

    python console_toggles.py --game <test copy> --save <test save> --out <folder> [job ...]

Jobs: baseline, load, save, restart (after save), menu. The only save it writes is
`nvftoggles`. Left out: tscr (stops scripts, and this test runs by script), ToggleNavmesh
(closes the original at once), tm (hides the console: judge it by a picture).
"""
import argparse
import ctypes
import shutil
import subprocess
import time
from pathlib import Path

TOGGLES = ("tgm tdm tcl tai tcai tdetect tg ts tws tlv tt ToggleLODLand tlik temo twf "
           "ToggleFootIK tfow").split()
MENU = "tgm tcl tai tg".split()
CONSOLE, ESCAPE, CLICK = 41, 1, 256


def key(code, after):
    return [f"HoldKey {code}", "!wait 6", f"ReleaseKey {code}", f"!wait {after}"]


def click(x, y, after):
    return [f"SetCursorPos {x} {y}", "!wait 10", *key(CLICK, after)]


def load(save):
    return [f"load {save}", "!wait 250", *key(CONSOLE, 40)]


def each(tag, toggles=TOGGLES):
    return [x for t in toggles for x in (f'PrintToConsole "## {tag} {t}"', t, "!wait 4")]


def health(tag):
    """God mode's own check: does damage take health?"""
    read = ["player.getav health", "!wait 6"]
    return [f'PrintToConsole "## health {tag}"', *read, "player.damageav health 10", "!wait 6", *read]


def jobs(save):
    return {
        "baseline": load(save) + health("normal") + each("first") + health("toggled") + each("second"),
        "load": load(save) + each("first") + [f"load {save}", "!wait 290"] + health("after load") + each("again"),
        "save": load(save) + health("normal") + each("first") + ["save nvftoggles", "!wait 120"],
        "restart": load("nvftoggles") + health("after restart") + each("again"),
        # The clicks fit an 800x600 window and need JIP LN's SetCursorPos.
        "menu": load(save) + each("first", MENU) + key(CONSOLE, 40) + key(ESCAPE, 90)
        + click(751, 375, 90) + click(485, 337, 500)  # Quit, then Main Menu
        + load(save) + health("after main menu") + each("again", MENU),
    }


def in_front():
    """The title of the window that gets the keys."""
    title = ctypes.create_unicode_buffer(200)
    ctypes.windll.user32.GetWindowTextW(ctypes.windll.user32.GetForegroundWindow(), title, 200)
    return title.value


def run(game, out, name, lines, limit=240):
    text = f"console_{name}.txt"
    feed = game / "LuckDriver.in.txt"
    (game / text).unlink(missing_ok=True)
    for ini in ("Fallout.ini", "FalloutPrefs.ini"):
        shutil.copy2(game / ini, out / f"{name}-before-{ini}")
    feed.write_text("\n".join(["!wait 60", f'scof "{text}"', "!wait 200", *lines, "!wait 20", "!quit"]) + "\n", "ascii")
    try:
        for step in (1, -1):  # one pixel and back: Windows lets a new window in front only after input
            ctypes.windll.user32.mouse_event(1, step, 0, 0, 0)
        subprocess.Popen([str(game / "nvse_loader.exe")], cwd=game, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        began, seen = time.time(), []
        time.sleep(8)
        while "falloutnv.exe" in subprocess.run(
            ["tasklist", "/FI", "IMAGENAME eq FalloutNV.exe"], capture_output=True, text=True
        ).stdout.lower():
            if time.time() - began > limit:
                raise SystemExit(f"{name}: still running after {limit} s, close the game by hand")
            seen.append("Fallout" in in_front())
            time.sleep(0.5)
    finally:
        feed.unlink(missing_ok=True)
    print(f"# {name} (in front in {sum(seen)} of {len(seen)} looks)")
    print((game / text).read_text("latin-1").strip())
    shutil.move(game / text, out / text)
    for ini in ("Fallout.ini", "FalloutPrefs.ini"):
        old = (out / f"{name}-before-{ini}").read_text("latin-1").splitlines()
        new = (game / ini).read_text("latin-1").splitlines()
        changed = sorted(set(old) ^ set(new))
        print(f"# {ini}:", "no line changed" if not changed else changed)
    if not any(line.strip() and not line.startswith(("##", "Bye")) for line in (out / text).read_text("latin-1").splitlines()):
        print("# NO RESULT: the commands printed nothing, so the console was closed")
        return False
    return True


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--game", type=Path, required=True)
    ap.add_argument("--save", required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("job", nargs="*")
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    todo = jobs(a.save)
    for name in a.job or todo:
        any(run(a.game, a.out, name, todo[name]) for _ in range(3))  # again if the game was not in front
