"""Two quest pilots in one co-op session: the host plays the chains, the guest follows.

The host's game runs the quest pilot on the walkthrough chains (`--pilot ...
--pilot-campaign`) with a lobby open on loopback (`--host`); the guest's game joins it
(`--join 127.0.0.1:<port>`) and runs the pilot's follower (`--pilot-follow`), which keeps
by the host's player through doors and fights. Both log each quest's state as it changes
(`coop-story:` lines, pilot.rs `story_log`), with the wall clock. Afterwards this compares
the two logs and writes `summary.md` / `summary.json`:

- **story desyncs**: a stage the host reached that the guest's game never heard, or heard
  late (more than `--late` seconds), and the end state of each quest on both sides;
- **guest own progress**: the host's quests the guest's own save never took a stage of
  (joint progression, docs/design/coop-shared-progress.md), for reading, not a failure;
- **the pilots' findings**: the host's (soft locks, stalls, with a second player in the
  world) and the follower's (`left_behind`, `cannot_follow`, `never_joined`);
- **co-op log lines** worth a look (lost host, refused, desync, resync, panics).

    python tools/smoke/pilot/coop_pair.py --exe <nvforever.exe> --data <Data> \
        --out F:/nvf-coop-pilot/run1 [--chains intro ghost-town-gunfight] [--minutes 60]

Each game gets its own home under `--out` (`host/`, `guest/`); a chain with its own start
save (`"save"`) starts the host from it when the home has it, else from New Game. Player
reports stay off: every run passes `--data`. [design]
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
CHAINS = REPO / "crates" / "fnv-game" / "walkthrough"
AIDS = {
    "NVF_PLAY_TEST_SCRIPT_MENUS": "900",
    "NVF_PLAY_AIDS_FROM_SCRIPTS": "1",
    "NVF_PLAY_TEST_UNATTENDED": "1",
    "NVF_PLAY_TEST_INTRO_SKIP": "1",
    "NVF_PLAY_TEST_COOP": "on",
    # The guest joins on loopback: no lobby on the live matchmaking service, whose
    # dashboard counts players' lobbies (a sweep's would skew it, as with player reports).
    "NVF_COOP_SIGNAL": "off",
}
STORY = re.compile(r"coop-story: (\S+) ([0-9A-F]{8}) (?:stage (-?\d+) running (\d) ended (\d)(?: done ([-\d,]*))?|gone) unix_ms (\d+)")
# Co-op log lines worth reading after a run (case-insensitive).
NOTABLE = re.compile(r"co-op: .*(lost|refused|desync|resync|not joined|timed out|gave up|failed|mismatch)|panicked|thread '.*' panicked", re.I)


def story(log: Path) -> dict[str, list[tuple[int, str, int | None, bool, bool]]]:
    """The `coop-story:` lines of a log, by view: (unix ms, quest, stage, running, ended)."""
    views: dict[str, list] = {}
    if not log.exists():
        return views
    for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
        m = STORY.search(line)
        if not m:
            continue
        view, quest, stage, running, ended, done, ms = m.groups()
        row = (int(ms), quest, None if stage is None else int(stage), running == "1", ended == "1")
        views.setdefault(view, []).append(row)
        # Each stage done counts as reached then (a stage that lasted a moment is heard only
        # in the done list).
        for d in (done or "").split(","):
            if d.lstrip("-").isdigit() and stage is not None and int(d) != int(stage):
                views.setdefault(view + "#done", []).append((int(ms), quest, int(d), running == "1", ended == "1"))
    return views


def compare(host: list, heard: list, own: list, late_s: float, guest_from: int | None, guest_until: int | None, heard_done: list = (), own_done: list = ()) -> dict:
    """Host stages against the guest's: missing, late, and the end states."""
    def stages(rows):
        seen: dict[tuple[str, int], int] = {}
        for ms, q, st, _, _ in rows:
            if st is not None and (q, st) not in seen:
                seen[(q, st)] = ms
        return seen

    def final(rows):
        # A quest gone from the host's story (stopped with no stage done) and one the guest
        # heard as not running and not ended are the same: stopped.
        out: dict[str, object] = {}
        for _, q, st, run, end in rows:
            out[q] = "stopped" if st is None or (not run and not end and st == 0) else (st, run, end)
        return out

    hs, gs, os_ = stages(host), stages(sorted([*heard, *heard_done])), stages(sorted([*own, *own_done]))
    missing, late = [], []
    for (q, st), ms in sorted(hs.items(), key=lambda kv: kv[1]):
        # Only what the host reached while the guest was there to hear it.
        if guest_from is not None and ms < guest_from:
            continue
        if guest_until is not None and ms > guest_until - 5000:
            continue
        got = gs.get((q, st))
        if got is None:
            missing.append({"quest": q, "stage": st, "host_unix_ms": ms})
        elif (got - ms) / 1000 > late_s:
            late.append({"quest": q, "stage": st, "late_s": round((got - ms) / 1000, 1)})
    hf, gf = final(host), final(heard)
    end_diff = [{"quest": q, "host": hf.get(q), "guest_heard": gf.get(q)} for q in sorted(set(hf) | set(gf)) if hf.get(q) != gf.get(q) and {hf.get(q), gf.get(q)} != {None, "stopped"}]
    own_missing = sorted({q for (q, st) in hs if guest_from is None or hs[(q, st)] >= guest_from} - {q for (q, _) in os_})
    return {"missing": missing, "late": late, "end_differs": end_diff, "own_never_took": own_missing}


def notable(log: Path, limit: int = 60) -> list[str]:
    if not log.exists():
        return []
    out = []
    for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
        if NOTABLE.search(line):
            out.append(line.strip()[:300])
            if len(out) >= limit:
                break
    return out


def first_heard_ms(views: dict) -> int | None:
    rows = views.get("guest-heard") or []
    return min((r[0] for r in rows), default=None)


def last_ms(views: dict) -> int | None:
    rows = [r for v in views.values() for r in v]
    return max((r[0] for r in rows), default=None)


def launch(cmd: list[str], env: dict, log: Path) -> subprocess.Popen:
    # Muted, as every smoke game: the output device plays silence while the sound runs on
    # as heard (engine/nvf-play/src/audio_out.rs); NVF_PLAY_TEST_MUTE=0 here lets it be heard.
    env.setdefault("NVF_PLAY_TEST_MUTE", "1")
    f = open(log, "w", encoding="utf-8", errors="replace")
    return subprocess.Popen(cmd, stdout=f, stderr=subprocess.STDOUT, env=env)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--exe", required=True)
    ap.add_argument("--data", required=True)
    ap.add_argument("--out", required=True, help="a folder for the homes, logs, reports and summary")
    ap.add_argument("--chains", nargs="+", default=["intro", "ghost-town-gunfight"], help="chains in story order (names in crates/fnv-game/walkthrough, or paths)")
    ap.add_argument("--port", type=int, default=47990, help="the host's UDP port on loopback")
    ap.add_argument("--minutes", type=float, default=60.0)
    ap.add_argument("--late", type=float, default=5.0, help="seconds after which a stage the guest heard counts as late")
    ap.add_argument("--guest-delay", type=float, default=20.0, help="seconds the host has to open its lobby before the guest starts")
    ap.add_argument("--size", default="1280x720")
    ap.add_argument("--host-at", default="0,0")
    ap.add_argument("--guest-at", default="1290,0")
    ap.add_argument("--start", default="", help="a save in the host's home to load instead of the first chain's own start")
    ap.add_argument("--start-save", default="", help="a .nvfsave both games start from (copied into each home): the batch's pilot-after-intro")
    ap.add_argument("--given", action="store_true", help="each chain from its own given state (--pilot-given), as the batch runs them: no campaign from the opening")
    ap.add_argument("--compare-only", action="store_true", help="compare the logs of an earlier run in --out")
    # The quest pilot's speed aids (#5165), for both games: they need an engine that has them.
    ap.add_argument("--low-load", action="store_true", help="vanilla graphics, no shadows, grass or LOD, a 60 FPS cap, lower process priority")
    ap.add_argument("--low-render", action="store_true", help="--pilot-low-render: at most 15 drawn frames a second")
    ap.add_argument("--fast-voice", action="store_true", help="--pilot-fast-voice: silent responses last 50 ms")
    ap.add_argument("--speed", type=float, default=None, help="--pilot-speed N for both games (1 to 12)")
    a = ap.parse_args(argv)

    out = Path(a.out)
    host_home, guest_home = out / "host", out / "guest"
    host_log, guest_log = out / "host.log", out / "guest.log"
    host_rep, guest_rep = out / "host-report.json", out / "guest-report.json"
    if not a.compare_only:
        for h in (host_home, guest_home):
            (h / "saves").mkdir(parents=True, exist_ok=True)
        chains = [Path(c) if Path(c).exists() else CHAINS / f"{c}.actions.json" for c in a.chains]
        for c in chains:
            if not c.exists():
                print(f"no chain {c}", file=sys.stderr)
                return 2
        base = [a.exe, "--data", a.data, "--play", "--no-voice", "--no-music", "--size", a.size, "--run-seconds", str(int(a.minutes * 60) + 120)]
        # Each game's own speed aids, after its pilot flags (they need --pilot or --pilot-follow).
        aids = [*(["--pilot-low-render"] if a.low_render else []), *(["--pilot-fast-voice"] if a.fast_voice else []), *(["--pilot-speed", str(a.speed)] if a.speed else [])]
        if a.low_load:
            base += ["--graphics", "vanilla", "--no-sun-shadows", "--no-grass", "--no-lod"]
            fast = a.speed is not None and a.speed > 1
            ini = ["[Settings]", "anti-aliasing=Off", "sun-shadows=Off", "light-shadows=Off", "ambient-occlusion=Off", "bloom=0", "glow=0",
                   "volumetric-clouds=Off", "upscaler=Off", "frame-generation=Off", "voice=0", "frame-cap=60", *(["display-sync=off"] if fast else [])]
            for h in (host_home, guest_home):
                (h / "NVForever.ini").write_text("".join(f"{line}\n" for line in ini), encoding="utf-8")
        guest_start = ["--new-game"]
        if a.start_save:
            src = Path(a.start_save)
            for h in (host_home, guest_home):
                shutil.copy2(src, h / "saves" / src.name)
            start = guest_start = ["--load", src.stem]
        else:
            first_save = a.start or json.loads(chains[0].read_text(encoding="utf-8")).get("save") or ""
            start = ["--load", first_save] if first_save and (host_home / "saves" / f"{first_save}.nvfsave").exists() else ["--new-game"]
        host_cmd = base + [f"--window-at={a.host_at}", *start, "--host", str(a.port)]
        for c in chains:
            host_cmd += ["--pilot", str(c)]
        host_cmd += ["--pilot-campaign", *(["--pilot-given"] if a.given else []), "--pilot-out", str(host_rep), "--pilot-minutes", str(a.minutes)]
        known = Path(__file__).with_name("known-differences.json")
        if known.exists():
            host_cmd += ["--pilot-known", str(known)]
        host_cmd += aids
        # The host lets the guest in when it asks (join approval), for the first minutes.
        admits = ",".join(f"{t}:admit" for t in range(10, 600, 4))
        host_env = dict(os.environ, NVFOREVER_HOME=str(host_home), NVF_PLAY_TEST_LOBBY=admits, **AIDS)
        guest_cmd = base + [f"--window-at={a.guest_at}", *guest_start, "--join", f"127.0.0.1:{a.port}", "--pilot-follow", "--pilot-out", str(guest_rep), "--pilot-minutes", str(a.minutes + 2), *aids]
        guest_env = dict(os.environ, NVFOREVER_HOME=str(guest_home), NVF_COOP_JOINT="1", **AIDS)
        for env in (host_env, guest_env):
            env.pop("NVF_REPORTS", None)
        for r in (host_rep, guest_rep):
            r.unlink(missing_ok=True)
        print("host: ", " ".join(host_cmd), flush=True)
        host = launch(host_cmd, host_env, host_log)
        print(f"host pid {host.pid}", flush=True)
        time.sleep(a.guest_delay)
        print("guest:", " ".join(guest_cmd), flush=True)
        guest = launch(guest_cmd, guest_env, guest_log)
        print(f"guest pid {guest.pid}", flush=True)
        deadline = time.monotonic() + a.minutes * 60 + 600
        while time.monotonic() < deadline and (host.poll() is None or guest.poll() is None):
            time.sleep(5)
        for p, name in ((host, "host"), (guest, "guest")):
            if p.poll() is None:
                print(f"{name} still running past the limit: stopped (pid {p.pid})", flush=True)
                p.kill()
        print(f"exits: host {host.returncode}, guest {guest.returncode}", flush=True)

    hv, gv = story(host_log), story(guest_log)
    result = compare(hv.get("host", []), gv.get("guest-heard", []), gv.get("guest-own", []), a.late, first_heard_ms(gv), last_ms(gv), gv.get("guest-heard#done", []), gv.get("guest-own#done", []))
    reports = {}
    for name, r in (("host", host_rep), ("guest", guest_rep)):
        try:
            reports[name] = json.loads(r.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as e:
            reports[name] = {"error": f"no report: {e}"}
    summary = {
        "story": result,
        "host_findings": reports["host"].get("findings", reports["host"].get("error")),
        "host_softlocks": reports["host"].get("softlocks"),
        "host_chains": reports["host"].get("chains"),
        "guest_findings": reports["guest"].get("findings", reports["guest"].get("error")),
        "guest_follow": reports["guest"].get("follow"),
        "notable": {"host": notable(host_log), "guest": notable(guest_log)},
    }
    out.mkdir(parents=True, exist_ok=True)
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    md = [f"# Co-op pilot pair: {out}", ""]
    md += [f"- story: {len(result['missing'])} host stages the guest never heard, {len(result['late'])} late (> {a.late:.0f} s), {len(result['end_differs'])} quests ending different, {len(result['own_never_took'])} host quests the guest's own save never took"]
    hf = summary["host_findings"] if isinstance(summary["host_findings"], list) else []
    gf = summary["guest_findings"] if isinstance(summary["guest_findings"], list) else []
    md += [f"- host: {summary['host_chains']} chains done, {summary['host_softlocks']} soft locks, {len(hf)} findings"]
    md += [f"- guest follower: {summary['guest_follow']}, {len(gf)} findings", ""]
    for title, rows in (("Host stages the guest never heard", result["missing"]), ("Heard late", result["late"]), ("Quests ending different", result["end_differs"])):
        md += [f"## {title}", ""] + ([f"- `{json.dumps(r)}`" for r in rows[:80]] or ["- none"]) + [""]
    md += ["## Host findings", ""] + ([f"- **{f['kind']}** ({f.get('chain')} step {f.get('step')} {f.get('op') or ''}): {f['text']}" for f in hf] or ["- none"]) + [""]
    md += ["## Guest findings", ""] + ([f"- **{f['kind']}**: {f['text']}" for f in gf] or ["- none"]) + [""]
    md += ["## Co-op log lines", ""] + [f"- host: `{l}`" for l in summary["notable"]["host"]] + [f"- guest: `{l}`" for l in summary["notable"]["guest"]] + [""]
    (out / "summary.md").write_text("\n".join(md), encoding="utf-8")
    print("\n".join(md[:6]))
    print(f"summary: {out / 'summary.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
