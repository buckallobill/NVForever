#!/usr/bin/env python3
"""How the original places, dims and scales menu text: a message box's `justify`, a `brightness`
or `alpha` whose operators begin without a `<copy>`, and a text's `zoom` with and without UIO.

Usage: python menu_text_probe.py COPY --stock DIR [JOB ...] [--uio DIR] [--mod DIR] [--message ID ...] [--text TEXT ...]
                                 [--device NAME] [--clean]
       python menu_text_probe.py --write OUTDIR --stock DIR JOB [--uio DIR] [--mod DIR]
       python menu_text_probe.py --read LOG

COPY   a copy of the game as tools/capture/casino_luck/README.md says (steps 1 to 3): xNVSE and JIP LN, no other plugin.
DIR of --stock: the menu files of `Fallout - Misc.bsa`, unpacked with `fnvtool bsa extract` (menus\\message_menu.xml in it).
JOB    stock  the game's own message box, and this probe's texts added to the HUD's file
       bare   as stock, but the box's title and text have no `justify`, and its text a lone `<mul>` on `brightness`
       uio    as bare, with the UIO plugin (--uio: its folder, with nvse and uio in it) and a file it includes
       mod    a mod's own Menus folder (--mod: the folder that holds Menus) with UIO; only the boxes are read
       Without a JOB: stock and bare, then uio and mod if their folders are given.
--message  shows this message of FalloutNV.esm too, after the three boxes; ID is its FormID, such as 0011E661.
--text     a script's box with this text too, %r for a line break.
--write    writes one job's files under OUTDIR\\Data, for NVForever's --mod-layer; its log is in <home>\\mods\\GameRoot.
--clean    takes every file of the probe out of COPY again (a run that is cut off leaves them there).

Each job starts a new game in COPY, shows three message boxes, and closes the game. The files put into COPY are
taken out afterwards. Nothing outside COPY is written, and no game program is read or changed. The log is
COPY\\menutext-JOB.log, fields split by "|":
  LOOP|time                          the script runs (at the main menu)
  RUN|time|job|xNVSE|JIP             versions
  T|tile|trait|value                 GetUIFloat; -999 is what it gives for a trait the tile lacks
  SHOT|time|name                     the screen stands still for 4 seconds from here, for a picture
  BOX|time|n|name                    a message box is open; its T lines follow
  DONE|time
"""
import argparse
import importlib.util
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
NAME = "menutext"
JOBS = ("stock", "bare", "uio", "mod")
BOX = "MessageMenu/NOGLOW_BRANCH/MM_MainRect"
BOX_TRAITS = ("justify", "x", "y", "width", "height", "wrapwidth", "brightness", "alpha", "visible")
HOLD = 4            # seconds the screen stands still for a picture
MADE = "nvfprobe-files.txt"   # in COPY: the files the probe put there
KEPT = "nvfprobe-kept"        # in COPY: what stood in their places (xNVSE runs any file left in its script folders, whatever its ending)
QUIET = 120                   # seconds without a log after which a job is stopped: its script isn't running

# The Hardcore question of a new game (a MESG with a title), and two boxes of a script's own words
# (the words between ^ aren't shown: that box's MM_Title reads visible 0).
BOXES = [("Hardcore question", ['ref rMsg = GetFormFromMod "FalloutNV.esm" "11E661"', "ShowMessage rMsg"]),
         ("script box without a title", ['MessageBoxEx "Probe text|Fine"']),
         ("script box, words between ^ first", ['MessageBoxEx "^Probe title^Probe text|Fine"'])]



def add_message(form):
    if not re.fullmatch(r"[0-9A-Fa-f]{1,8}", form):
        raise argparse.ArgumentTypeError(f"{form} is no FormID")
    BOXES.append((f"message {form.upper()}", [f'ref rMsg = GetFormFromMod "FalloutNV.esm" "{form.lstrip("0").upper()}"', "ShowMessage rMsg"]))
    return form


def add_text(text):
    if not text.isascii() or set(text) & set('|"^\r\n'):
        raise argparse.ArgumentTypeError('plain ASCII without | " ^, and %r for a line break')
    BOXES.append((f"text of {len(text.replace('%r', ' '))} letters, {text.count('%r')} breaks", [f'MessageBoxEx "{text}|Fine"']))
    return text


ZOOMS = (100, 75, 50, 200, 0.1)


def _text(name, y, body, x=60):
    return (f'<text name="{name}"><string>{name[5:]}</string><font>2</font><x>{x}</x><y>{y}</y>'
            f"<depth>50</depth><visible>&true;</visible>{body}</text>")


# Tiles of our own; nothing here comes from the game's files.
HUD_TILES = "\n".join([
    "<!-- NVForever menu text probe -->",
    _text("NVFP_Plain", 60, ""),
    _text("NVFP_Dim", 95, "<brightness><mul>0.8</mul></brightness>"),
    _text("NVFP_Dim40", 130, "<brightness><mul>0.4</mul></brightness>"),
    _text("NVFP_Dim40Copy", 165, "<brightness><copy>255</copy><mul>0.4</mul></brightness>"),
    _text("NVFP_Sub", 200, "<brightness><sub>55</sub></brightness>"),
    _text("NVFP_Fade", 235, "<alpha><mul>0.4</mul></alpha>"),
    _text("NVFP_FadeCopy", 270, "<alpha><copy>255</copy><mul>0.4</mul></alpha>"),
    _text("NVFP_Other", 305, "<_mul><mul>2</mul></_mul><_add><add>5</add></_add><_nest><copy>10</copy><add><add>5</add></add></_nest>"),
    '<image name="NVFP_Image"><x>60</x><y>340</y><width>40</width><height>10</height><depth>50</depth><visible>&true;</visible>'
    "<filename>Interface\\Shared\\solid.dds</filename><brightness><mul>0.8</mul></brightness><alpha><mul>0.4</mul></alpha></image>",
    '<rect name="NVFP_Rect"><brightness><add>40</add></brightness><alpha><add>40</add></alpha></rect>',
    *[_text(f"NVFP_Own{str(z).replace('.', '_')}", 380 + 60 * i, f"<zoom>{z}</zoom>") for i, z in enumerate(ZOOMS)],
    _text("NVFP_Zero", 60, "<zoom>0</zoom>", 900),
    _text("NVFP_Minus", 100, "<zoom>-1</zoom>", 900),
    _text("NVFP_Scale", 140, "<zoom>&scale;</zoom>", 900),
    _text("NVFP_One", 180, "<zoom>1</zoom>", 900),
    _text("NVFP_Ten", 220, "<zoom>10</zoom>", 900),
    _text("NVFP_Left50", 260, "<zoom>50</zoom><justify>&left;</justify>", 900),
    _text("NVFP_Center50", 300, "<zoom>50</zoom><justify>&center;</justify>", 900),
    _text("NVFP_Right50", 340, "<zoom>50</zoom><justify>&right;</justify>", 900),
    _text("NVFP_Mark", 380, "", 900),
    _text("NVFP_wrapped in three lines", 420, "<wrapwidth>120</wrapwidth>", 900).replace("NVFP_wrapped in three lines", "NVFP_Wrap"),
    _text("NVFP_wrapped in three lines", 560, "<wrapwidth>120</wrapwidth><zoom>50</zoom>", 900).replace("NVFP_wrapped in three lines", "NVFP_Wrap50"),
    _text("NVFP_Target50", 440, "", 500),
    _text("NVFP_Target0_1", 500, "", 500),
    # A script writes the zoom of these two (lk_set).
    _text("NVFP_Set50", 320, "", 500),
    _text("NVFP_Over50", 380, "<zoom>100</zoom>", 500),
    ""])
# UIO's side: a zoom added to two texts of the menu's own file, and a text the included file makes.
UIO_FILES = {"menus/prefabs/nvfprobe/zoom50.xml": "<zoom>50</zoom>", "menus/prefabs/nvfprobe/zoom0_1.xml": "<zoom>0.1</zoom>",
             "menus/prefabs/nvfprobe/made.xml": _text("NVFP_Made50", 560, "<zoom>50</zoom>", 500),
             "uio/public/nvfprobe.txt": "nvfprobe\\zoom50.xml::HUDMainMenu::NVFP_Target50\r\ntrue\r\n"
                                        "nvfprobe\\zoom0_1.xml::HUDMainMenu::NVFP_Target0_1\r\ntrue\r\n"
                                        "nvfprobe\\made.xml::HUDMainMenu::HUDMainMenu\r\ntrue\r\n"}
SHADES = [("NVFP_" + n, t) for n in ("Plain", "Dim", "Dim40", "Dim40Copy", "Sub", "Fade", "FadeCopy", "Image", "Rect") for t in ("brightness", "alpha")]
HUD_READS = SHADES + [("NVFP_Other", t) for t in ("_mul", "_add", "_nest")]
ZOOM_READS = [(n, t) for n in [*(f"NVFP_Own{str(z).replace('.', '_')}" for z in ZOOMS), "NVFP_Target50", "NVFP_Target0_1", "NVFP_Made50"]
              for t in ("zoom", "width", "height")]
ZOOM_READS += [("NVFP_" + n, t) for n in ("Zero", "Minus", "Scale", "One", "Ten", "Left50", "Center50", "Right50", "Wrap", "Wrap50") for t in ("zoom", "x", "width", "height")]
ZOOM_READS += [("NVFP_" + n, t) for n in ("Set50", "Over50") for t in ("zoom", "width", "height")]
# The HUD's needs words, whose zoom the game writes.
ZOOM_READS += [("HardcoreMode/" + n, t) for n in ("Dehydration", "Hunger") for t in ("zoom", "x", "width", "height")]


# --- the files of a job

def bare_box(xml):
    """The stock message box's file without its two texts' `justify`, and with a lone `<mul>` on the text's `brightness`."""
    out, seen = [], 0
    for part in re.split(r"(?=<text\b)", xml):
        name = re.match(r'<text\s+name="(MM_Title|MM_MessageText)"\s*>', part)
        if name:
            body, tail = part.split("</text>", 1)
            body, n = re.subn(r"<justify>[^<]*</justify>", "", body)
            if n != 1:
                raise ValueError(f"{name[1]}: expected one justify, found {n}")
            if name[1] == "MM_MessageText":
                body = body[:name.end()] + "<brightness><mul>0.8</mul></brightness>" + body[name.end():]
            part, seen = body + "</text>" + tail, seen + 1
        out.append(part)
    if seen != 2:
        raise ValueError("the file has no MM_Title and MM_MessageText of its own")
    return "".join(out)


def with_tiles(hud):
    at = hud.lower().rfind("</menu>")
    if at < 0 or "NVFP_" in hud:
        raise ValueError("not an unchanged hud_main_menu.xml")
    return hud[:at] + HUD_TILES + hud[at:]


def find(folder, rel):
    """A file by its path in any letter case, as Windows finds it."""
    at = Path(folder)
    for part in rel.split("/"):
        at = next((p for p in at.iterdir() if p.name.lower() == part), None) if at.is_dir() else None
        if at is None:
            sys.exit(f"{folder}: no {rel}")
    return at


def tree(folder, into):
    return {f"{into}/{p.relative_to(folder).as_posix()}": p.read_bytes() for p in sorted(Path(folder).rglob("*")) if p.is_file()}


def files(job, stock, uio=None, mod=None):
    """Everything a job puts under COPY\\Data: path and contents."""
    out = {}
    if job in ("uio", "mod"):
        if not uio:
            sys.exit(f"{job}: name UIO's folder with --uio")
        out |= {f"NVSE/Plugins/{(p := find(uio, 'nvse/plugins/ui_organizer.dll')).name}": p.read_bytes()} | tree(find(uio, "uio"), "uio")
    if job == "mod":
        if not mod:
            sys.exit("mod: name the mod's folder with --mod")
        out |= tree(find(mod, "menus"), "menus")
    else:
        read = lambda rel: find(stock, rel).read_text("cp1252")
        out["menus/main/hud_main_menu.xml"] = with_tiles(read("menus/main/hud_main_menu.xml")).encode("cp1252")
        if job != "stock":
            out["menus/message_menu.xml"] = bare_box(read("menus/message_menu.xml")).encode("cp1252")
        if job == "uio":
            out |= {k: v.encode("ascii") for k, v in UIO_FILES.items()}
    return out | scripts(job)


# --- the in-game scripts: script functions only

def g(k):
    return f'Player.AuxVarGetFlt "*lk_{k}"'


def s(k, v):
    return f'Player.AuxVarSetFlt "*lk_{k}" {v}'


def call(name, pad=""):
    return [f'{pad}let rFn := CompileScript "{name}.gek"', f"{pad}if rFn", f"{pad}  Call rFn", f"{pad}endif"]


def log(line="sOut"):
    return f'WriteStringToFile "{NAME}.log" 1 "%z%r" {line}'


def udf(lines):
    return "\r\n".join(["begin Function {}", *[" " + x for x in lines], "end", ""]).encode("ascii")


def reads(root, pairs):
    out = ["float v = 0", 'string_var sOut = ""']
    for tile, trait in pairs:
        out += [f'let v := GetUIFloat "{root}{"/" + tile if tile else ""}/{trait}"',
                f'let sOut := sv_Construct "T|{tile or root.rsplit("/", 1)[1]}|{trait}|%.3f" v', log()]
    return [*out, "sv_Destruct sOut"]


def scripts(job):
    play = "mm == 0 || mm == 1023 || mm == 1002 || mm == 1028"
    # xNVSE 6.4.8 refuses to compile `!(a || b)`, so the opposite is spelled out.
    not_play = play.replace("==", "!=").replace("||", "&&")
    away = ["CloseActiveMenu", 'ClickMenuButton "MessageMenu#1" 1']
    say = lambda text, *args: [f'let sOut := sv_Construct "{text}" {" ".join(args)}'.rstrip(), log()]
    show, named = [], []
    for i, (name, _) in enumerate(BOXES):
        word = "if" if i == 0 else "elseif"
        show += [f"{word} b == {i}", *call(f"lk_show{i}", "  ")]
        named += [f"{word} b == {i}", *["  " + x for x in say(f"BOX|%.3f|%g|{name}", "t", "b")]]
    ind = lambda pad, lines: [pad + x for x in lines]
    loop = ["ref rFn = Player", 'string_var sOut = ""', *[f"int {k} = {g(k)}" for k in ("st", "ph", "b", "s")], f"float t0 = {g('t0')}",
            "float t = GetSessionTime", "float d = t - t0", "int mm = GetActiveMenuMode", s("st", "(st + 1)"),
            "if st == 0", *ind("  ", say("LOOP|%.3f", "t")), "endif",
            "if ph > 1", "  return", "endif",
            "if ph == 0", "  if mm == 1013", "    if (st % 600) == 45", "      CenterOnCell GSDocMitchellHouse", "    endif",
            f"  elseif {play}", "    SetInChargen 0", "    EnablePlayerControls 1 1 1 1 1 1 1", f"    {s('ph', 1)}", "    SetHardcore 1", f"    {s('t0', '(t + 6)')}",
            *([] if job == "mod" else call("lk_set", "    ")),
            *ind("    ", say(f"RUN|%.3f|{job}|%g|%g", "t", "(GetNVSEVersionFull)", '(GetPluginVersion "JIP LN NVSE")')),
            "  elseif (st % 30) == 0", *ind("    ", away), "  endif", "  return", "endif",
            # A help or tutorial box of the game's own is closed, and the wait begins again.
            f"if s == 0 && d < 0 && ({not_play})", "  if (st % 10) == 0", *ind("    ", away), "  endif", f"  {s('t0', '(t + 3)')}", "  return", "endif",
            "if s == 0 && d > 0", *([] if job == "mod" else ind("  ", [*call("lk_hud"), *call("lk_zoom")])), *ind("  ", say("SHOT|%.3f|hud", "t")),
            f"  {s('t0', 't')}", f"  {s('s', 1)}",
            f"elseif s == 1 && d > {HOLD + 1}", *ind("  ", [*show, "endif"]), f"  {s('t0', 't')}", f"  {s('s', 2)}",
            "elseif s == 2 && mm == 1001 && d > 1.5", *ind("  ", [*named, "endif", *call("lk_box"), *say("SHOT|%.3f|box%g", "t", "b")]),
            f"  {s('t0', 't')}", f"  {s('s', 3)}",
            "elseif s == 2 && d > 15", *ind("  ", say("FAIL|%.3f|box %g did not open", "t", "b")), f"  {s('t0', 't')}", f"  {s('s', 3)}",
            f"elseif s == 3 && d > {HOLD + 1} && mm == 1001 && (st % 20) == 0", *ind("  ", away),
            f"elseif s == 3 && d > {HOLD + 1} && mm != 1001", f"  {s('b', '(b + 1)')}", f"  {s('t0', f'(t - {HOLD - 1})')}", f"  {s('s', 1)}",
            f"  if (b + 1) >= {len(BOXES)}", *ind("    ", say("DONE|%.3f", "t")), f"    {s('ph', 2)}", "    con_QuitGame", "  endif",
            "endif", "sv_Destruct sOut"]
    udfs = {"lk_loop": loop, "lk_hud": reads("HUDMainMenu", HUD_READS), "lk_zoom": reads("HUDMainMenu", ZOOM_READS),
            "lk_set": [f'SetUIFloat "HUDMainMenu/NVFP_{n}/zoom" 50' for n in ("Set50", "Over50")],
            "lk_box": reads(BOX, [("MM_Title", t) for t in BOX_TRAITS] + [("MM_MessageText", t) for t in BOX_TRAITS] + [("", "width")]),
            **{f"lk_show{i}": lines for i, (_, lines) in enumerate(BOXES)}}
    begin = "\r\n".join([*(s(k, 0) for k in ("st", "ph", "b", "s", "t0")), 'SetGameMainLoopCallback (CompileScript "lk_loop.gek") 1 1 3', ""])
    return {f"NVSE/user_defined_functions/{k}.gek": udf(v) for k, v in udfs.items()} | {"NVSE/Plugins/Scripts/gr_menu_text.txt": begin.encode("ascii")}


# --- putting them into the copy, and taking them out

def clean(game):
    """Take out what the probe put in, and put back what stood there."""
    made = game / MADE
    if not made.exists():
        return
    for rel in made.read_text("utf-8").splitlines():
        path, kept = game / rel, game / KEPT / rel
        path.unlink(missing_ok=True)
        if kept.exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            kept.replace(path)
        for up in path.parents:
            if up == game / "Data" or up == game or not up.is_dir() or any(up.iterdir()):
                break
            up.rmdir()
    made.unlink()
    shutil.rmtree(game / KEPT, ignore_errors=True)


def put(game, wanted):
    clean(game)
    with (game / MADE).open("w", encoding="utf-8", newline="\n") as made:
        for rel, data in wanted.items():
            path = game / rel
            made.write(rel + "\n")
            made.flush()
            if path.exists():
                (game / KEPT / rel).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(path, game / KEPT / rel)
            if data is None:
                path.unlink(missing_ok=True)
                continue
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)


def runner():
    """creature_dt's runner: its checks of the copy, its settings and its watch over the launcher."""
    spec = importlib.util.spec_from_file_location("creature_dt_run_original", HERE / "creature_dt/run_original.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def job_files(game, job, args, run):
    settings = {**run.SETTINGS, "Archive": {"bInvalidateOlderFiles": "1", "SInvalidationFile": ""},
                "Display": {**run.SETTINGS["Display"], "iSize W": "1280", "iSize H": "720", "sD3DDevice": run.find_device(game, args.device)}}
    text = run.run_repeat.with_settings((game / "Fallout_default.ini").read_text("cp1252"), settings).encode("cp1252")
    others = [p for p in (game / "Data/NVSE/Plugins/Scripts").glob("*") if p.is_file()]
    wanted = {f"Data/{k}": v for k, v in files(job, args.stock, args.uio, args.mod).items()}
    # Scripts of another run in the same copy would start with the game: they stand aside (None).
    wanted |= {p.relative_to(game).as_posix(): None for p in others if p.name != "gr_menu_text.txt"}
    return wanted | {n: text for n in ("Fallout_default.ini", "Fallout.ini", "FalloutPrefs.ini")}


def refused(nvse_log, since):
    """The probe's scripts that xNVSE would not compile in this start, by its own log."""
    if not nvse_log.exists() or nvse_log.stat().st_mtime < since:
        return []
    ours = "|".join(k.rsplit("/", 1)[1] for k in scripts("stock") if k.endswith(".gek"))
    return re.findall(rf"Failed to precompile script file at \S*/({ours})\s", nvse_log.read_text("latin-1"))


def play(game, job, run):
    out = game / f"{NAME}.log"
    out.unlink(missing_ok=True)
    before, games, stop = run.processes(run.LAUNCHER), set(), False
    print(f"{job}: starting", flush=True)
    began = time.time()
    subprocess.Popen([str(game / "nvse_loader.exe")], cwd=game)
    limit = 240 + 20 * len(BOXES)
    why = f"after {limit} seconds"
    while time.time() - began < limit:
        now = run.processes(run.GAME)
        games |= now
        run.stop_at_launcher(before, games)
        if games and not now:
            break
        if not games and time.time() - began > 60:
            sys.exit("The game did not start. Is Steam running?")
        if bad := refused(game / "nvse.log", began):
            why = "early: xNVSE refused " + ", ".join(bad)
        elif not out.exists() and time.time() - began > QUIET:
            why = f"after {QUIET} seconds without a log"
        else:
            time.sleep(1)
            continue
        stop = True
        break
    else:
        stop = True
    if stop:
        for pid in games:
            subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)
        print(f"{job}: stopped {why}", flush=True)
        for _ in range(20):   # its files can be taken out once it is gone
            if not games & run.processes(run.GAME):
                break
            time.sleep(1)
    if not out.exists():
        sys.exit(f"{job}: no log. nvse.log in the copy says which script failed.")
    kept = out.replace(game / f"{NAME}-{job}.log")
    text = kept.read_text("latin-1")
    if job in ("uio", "mod"):
        told = [x.strip() for x in (game / "nvse.log").read_text("latin-1").splitlines() if "ui_organizer" in x.lower()]
        print("\n".join(told) or "nvse.log doesn't name UIO: the plugin didn't load", flush=True)
    print(f"{job}: {'done' if 'DONE|' in text else 'NOT FINISHED'}\n{table(text)}", flush=True)


# --- reading a log

def table(text):
    """The log as one line a tile: its traits in the order read."""
    out, tile = [], None
    for line in text.splitlines():
        f = line.strip().split("|")
        if f[0] == "T" and len(f) == 4:
            if f[1] != tile:
                tile = f[1]
                out.append(f"  {tile}:")
            out[-1] += f" {f[2]} {float(f[3]):g}" if float(f[3]) != -999 else f" {f[2]} none"
        elif f[0] in ("RUN", "BOX", "FAIL", "DONE"):
            tile = None
            out.append(" ".join([f[0], *f[2:]]))
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("copy", type=Path, nargs="?")
    ap.add_argument("jobs", nargs="*", metavar="JOB")
    for name in ("--stock", "--uio", "--mod", "--read"):
        ap.add_argument(name, type=Path)
    ap.add_argument("--message", type=add_message, action="append")
    ap.add_argument("--text", type=add_text, action="append")
    ap.add_argument("--device")
    ap.add_argument("--write", type=Path)
    ap.add_argument("--clean", action="store_true")
    args = ap.parse_args(argv)
    if args.read:
        print(table(args.read.read_text("latin-1")))
        return 0
    if args.write:
        jobs = [str(args.copy), *args.jobs] if args.copy else []
        if len(jobs) != 1 or jobs[0] not in JOBS or not args.stock:
            ap.error("--write takes one job and --stock")
        for rel, data in files(jobs[0], args.stock, args.uio, args.mod).items():
            path = args.write / "Data" / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        return 0
    if not args.copy or set(args.jobs) - set(JOBS):
        ap.error("name the game's copy, and only jobs from " + ", ".join(JOBS))
    if args.clean:
        clean(args.copy)
        return 0
    if not args.stock:
        ap.error("--stock is missing")
    jobs = args.jobs or ["stock", "bare", *(["uio"] if args.uio else []), *(["mod"] if args.uio and args.mod else [])]
    run = runner()
    clean(args.copy)
    wrong = run.run_repeat.problems(args.copy)
    if wrong:
        sys.exit("Not started:\n- " + "\n- ".join(wrong))
    if run.processes(run.GAME):
        sys.exit("Fallout: New Vegas is running already. Close it first.")
    for job in jobs:
        put(args.copy, job_files(args.copy, job, args, run))
        try:
            play(args.copy, job, run)
        finally:
            clean(args.copy)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
