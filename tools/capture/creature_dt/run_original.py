"""Play the creature armor runs in a copy of the original game (Windows).

Usage: python run_original.py COPY [JOB ...] [--jip-defaults] [--device NAME] [--prepare]

COPY is a folder made as tools/capture/casino_luck/README.md says (steps 1 to 3): xNVSE and JIP LN, no other plugin.
JOB: full (default), extra, guns, worn, wear, wear2, wear3, short. The game closes by itself after each.
A job with armed troopers is played in parts, a new start of the game after each trooper, because the original often crashed
in the case after one: guns in four parts, wear2 in three, wear3 in two. The other jobs are one start each.
Every JIP LN game patch is switched off, unless --jip-defaults is given. --prepare writes the files and starts nothing.
The logs are COPY\\creaturedt-JOB.log, with JIP's defaults creaturedt-JOB-jip-defaults.log; those of
parts end in -1, -2 and so on. This script writes nothing outside COPY.

The copy's settings must name the graphics card (sD3DDevice): in the one start without that line the game opened its launcher
instead. The name comes from --device, else from the copy's FalloutPrefs.ini, else from your own in Documents, which is only read.
A job or part the game crashes in is started again from its beginning, three starts at most; each cut-off log is kept as
COPY\\creaturedt-JOB-unfinished-N.log. If the player never got to the runway, the setup is at fault and nothing is started again.
If the game opens the launcher all the same, that launcher is closed and the run stops.
"""
import csv
import importlib.util
import re
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name, path):
    """A module by its file: casino_luck has a make_scripts.py too."""
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# casino_luck's runner finds its own modules first, if this folder isn't in front of it.
sys.path[:] = [p for p in sys.path if Path(p or ".").resolve() != HERE]
run_repeat = load("casino_run_repeat", HERE.parent / "casino_luck/run_repeat.py")
make_scripts = load("creature_dt_make_scripts", HERE / "make_scripts.py")
analyze = load("creature_dt_analyze", HERE / "analyze.py")

GAME, LAUNCHER = "FalloutNV.exe", "FalloutNVLauncher.exe"
JOBS = ("full", "extra", "guns", "worn", "wear", "wear2", "wear3", "short")
TRIES = 3   # starts of a job or part, when the game crashes in the middle of it
# As in the runs in counts/: real speed, and no autosaves.
SETTINGS = {"General": {**run_repeat.SETTINGS["General"], "iFPSClamp": "0"}, "Display": run_repeat.SETTINGS["Display"],
            "GamePlay": {k: "0" for k in ("bSaveOnInteriorExteriorSwitch", "bSaveOnRest", "bSaveOnTravel", "bSaveOnWait")},
            "SaveGame": {"bAllowScriptedAutosave": "0"}}


def documents():
    """The user's Documents folder, which can be moved (OneDrive)."""
    try:
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders") as key:
            return Path(winreg.QueryValueEx(key, "Personal")[0])
    except (ImportError, OSError):
        return Path.home() / "Documents"


def device_in(ini):
    """The graphics card an INI file names, as it stands there; None without one."""
    if not ini.is_file():
        return None
    m = re.search(r"^[ \t]*sD3DDevice[ \t]*=[ \t]*(\S[^\r\n]*)", ini.read_text("cp1252", errors="replace"), re.M | re.I)
    name = m[1].strip() if m else ""
    return name if name.strip('" ') else None


def find_device(game, given=None):
    if given and given.strip('" '):
        return '"' + given.strip('" ') + '"'
    own = documents() / "My Games/FalloutNV/FalloutPrefs.ini"
    found = device_in(game / "FalloutPrefs.ini") or device_in(own)
    if not found:
        sys.exit(f"Not started: no file names your graphics card (sD3DDevice), neither the copy's FalloutPrefs.ini nor {own}. "
                 'Start the game once from Steam, so that it writes the name, or give it: --device "NVIDIA GeForce RTX 4080"')
    return found


def processes(name):
    """The ids of the running programs of that name."""
    out = subprocess.run(["tasklist", "/FI", f"IMAGENAME eq {name}", "/FO", "CSV", "/NH"], capture_output=True, text=True).stdout
    return {int(row[1]) for row in csv.reader(out.splitlines()) if len(row) > 1 and row[0].lower() == name.lower()}


def parent(pid):
    out = subprocess.run(["powershell", "-NoProfile", "-Command", f'(Get-CimInstance Win32_Process -Filter "ProcessId={pid}").ParentProcessId'],
                         capture_output=True, text=True).stdout.strip()
    return int(out) if out.isdigit() else None


def stop_at_launcher(before, games):
    """Stop everything if a launcher came up since the start. Only one that this run's game started is closed."""
    new = processes(LAUNCHER) - before
    if not new:
        return
    left = []
    for pid in sorted(new):
        if parent(pid) in games:
            # By force: a launcher that closes in its own way may save its settings to Documents.
            subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)
        else:
            left.append(pid)
    sys.exit("Stopped: the game's launcher came up instead of the game."
             + (" It is still open, because it isn't certain that this run's game started it: please close it yourself." if left else " It was closed.")
             + " Check that sD3DDevice in the copy's FalloutPrefs.ini is the name of your graphics card (--device sets it).")


def prepare(game, job, jip_defaults, device, cases=None):
    default, kept = game / "Fallout_default.ini", game / "Fallout_default.ini.before-creature-dt"
    if not kept.exists():
        kept.write_bytes(default.read_bytes())
    settings = {**SETTINGS, "Display": {**SETTINGS["Display"], "sD3DDevice": device}}
    text = run_repeat.with_settings(kept.read_text("cp1252"), settings)
    for name in ("Fallout_default.ini", "Fallout.ini", "FalloutPrefs.ini"):
        (game / name).write_bytes(text.encode("cp1252"))
    for old in (game / "Data/NVSE/user_defined_functions").glob("lk_*.gek"):
        old.unlink()
    make_scripts.main(game, job, cases=cases)
    ini = game / "Data/NVSE/Plugins/jip_nvse.ini"
    if jip_defaults:
        ini.unlink(missing_ok=True)
    else:
        ini.write_bytes((HERE / "jip-all-off.ini").read_bytes())


def play(game, name):
    for n in range(1, TRIES + 1):
        if start(game, name):
            return
        log = game / "creaturedt.log"
        text = log.read_text("latin-1") if log.exists() else ""
        if log.exists():
            log.replace(game / f"creaturedt-{name}-unfinished-{n}.log")
        print(f"{name}: start {n} of at most {TRIES} did not finish, {text.count('END|')} cases were done", flush=True)
        if "DID|" not in text:
            break
    sys.exit(f"{name}: stopped. nvse.log and creaturedt-{name}-unfinished-*.log say how far it came.")


def verdict(log):
    """How many cases gave a result, and which did not."""
    cases, shown = analyze.read(log)
    bad = [f"{c['name']} ({why})" for c in cases.values() if (why := analyze.not_valid(c))]
    failed = sum(x.startswith("FAIL ") for x in shown)
    return f"{len(cases) - len(bad)} cases valid, {failed} left out by a failed check, {len(bad)} NOT VALID" + (": " + "; ".join(bad) if bad else "")


def start(game, name):
    """One start of the game. True when the job came to its end."""
    log = game / "creaturedt.log"
    log.unlink(missing_ok=True)
    before, games = processes(LAUNCHER), set()
    print(f"{name}: starting", flush=True)
    subprocess.Popen([str(game / "nvse_loader.exe")], cwd=game)
    for _ in range(120):
        games |= processes(GAME)
        stop_at_launcher(before, games)
        if games:
            break
        time.sleep(.5)
    else:
        sys.exit("The game did not start. Is Steam running?")
    while processes(GAME):
        stop_at_launcher(before, games)
        time.sleep(2)
    if not log.exists() or "DONE|" not in log.read_text("latin-1"):
        # The launcher can come up a little after the game has gone.
        for _ in range(10):
            stop_at_launcher(before, games)
            time.sleep(1)
        return False
    log = log.replace(game / f"creaturedt-{name}.log")
    print(f"{name}: done, {verdict(log)}", flush=True)
    return True


def main(args):
    args, given = list(args), None
    if "--device" in args:
        i = args.index("--device")
        given = args[i + 1] if i + 1 < len(args) else sys.exit(__doc__)
        del args[i:i + 2]
    names = [a for a in args if not a.startswith("--")]
    if not names or set(names[1:]) - set(JOBS) or {a for a in args if a.startswith("--")} - {"--jip-defaults", "--prepare"}:
        sys.exit(__doc__)
    game, jobs = Path(names[0]), names[1:] or ["full"]
    wrong = run_repeat.problems(game)
    if wrong:
        sys.exit("Not started:\n- " + "\n- ".join(wrong))
    if "--prepare" not in args and processes(GAME):
        sys.exit("Fallout: New Vegas is running already. Close it first.")
    device = find_device(game, given)
    for job in jobs:
        name = job + ("-jip-defaults" if "--jip-defaults" in args else "")
        parts = make_scripts.parts(job)
        if "--prepare" in args or len(parts) == 1:
            prepare(game, job, "--jip-defaults" in args, device)
            if "--prepare" not in args:
                play(game, name)
            continue
        for n, cases in enumerate(parts, 1):
            prepare(game, job, "--jip-defaults" in args, device, cases)
            play(game, f"{name}-{n}")


if __name__ == "__main__":
    main(sys.argv[1:])
