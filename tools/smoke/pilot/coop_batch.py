"""Every walkthrough chain in a co-op pair (coop_pair.py), a few pairs at once.

Each chain: the host plays it from its own given state on top of the start save
(`--pilot-campaign --pilot-given`, as `batch.py` runs the solo sweep), the guest follows
(`--pilot-follow`); both start from a copy of the start save. One folder per chain under
`--out`; chains with a `summary.json` already are skipped (`--resume` is the default).
At the end `summary.md` / `summary.json` rank the chains: soft locks and co-op trouble
first (stages the guest never heard, quests ending different, the follower left behind
or unable to follow).

    python tools/smoke/pilot/coop_batch.py --exe <nvforever.exe> --data <Data> \
        --start-save F:/nvf-coop-pilot/pilot-after-intro.nvfsave --out F:/nvf-coop-pilot/sweep \
        [--jobs 2] [--minutes 20] [--only a b]

Player reports stay off: every run passes `--data`. [design]
"""

from __future__ import annotations
import shlex

import argparse
import concurrent.futures
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import coop_pair  # noqa: E402

SKIP = {"intro", "new-game"}
# Window spots and ports for each job slot (two games a slot).
SLOTS = [("0,0", "970,0", 47990), ("0,560", "970,560", 47994), ("1940,0", "1940,560", 47998)]


def chains(only: list[str]) -> list[str]:
    if only:
        return only
    return sorted(p.name[: -len(".actions.json")] for p in coop_pair.CHAINS.glob("*.actions.json") if p.name[: -len(".actions.json")] not in SKIP)


def weight(s: dict) -> int:
    st = s.get("story", {})
    gf = s.get("guest_findings") if isinstance(s.get("guest_findings"), list) else []
    hf = s.get("host_findings") if isinstance(s.get("host_findings"), list) else []
    w = 50 * (s.get("host_softlocks") or 0) + 10 * len(st.get("missing", [])) + 5 * len(st.get("end_differs", [])) + 3 * len(st.get("late", []))
    w += sum(20 if f["kind"] in ("left_behind", "cannot_follow", "never_joined") else 2 for f in gf)
    w += sum(10 if f["kind"] in ("softlock", "no_way_out", "pilot_held", "player_died") else 1 for f in hf)
    return w


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--exe", required=True)
    ap.add_argument("--data", required=True)
    ap.add_argument("--start-save", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--jobs", type=int, default=2)
    ap.add_argument("--minutes", type=float, default=20.0)
    ap.add_argument("--only", nargs="*", default=[])
    ap.add_argument("--redo", action="store_true", help="run chains that have a summary again")
    ap.add_argument("--pair-args", default="", help='more coop_pair.py options for every pair, one string: --pair-args="--low-load --low-render --fast-voice --speed 2"')
    a = ap.parse_args()
    out = Path(a.out)
    todo = [c for c in chains(a.only) if a.redo or not (out / c / "summary.json").exists()]
    print(f"{len(todo)} chains to run, {a.jobs} pairs at once", flush=True)
    free = list(range(min(a.jobs, len(SLOTS))))

    import threading
    lock = threading.Lock()

    def one(chain: str) -> None:
        with lock:
            slot = free.pop()
        try:
            h, g, port = SLOTS[slot]
            coop_pair.main(["--exe", a.exe, "--data", a.data, "--out", str(out / chain), "--chains", chain, "--given",
                            "--start-save", a.start_save, "--minutes", str(a.minutes), "--port", str(port),
                            "--size", "960x540", "--host-at", h, "--guest-at", g, *shlex.split(a.pair_args)])
            print(f"done: {chain}", flush=True)
        except Exception as e:  # one chain's trouble does not stop the sweep
            print(f"failed: {chain}: {e}", flush=True)
        finally:
            with lock:
                free.append(slot)

    with concurrent.futures.ThreadPoolExecutor(max_workers=len(free)) as pool:
        list(pool.map(one, todo))

    rows = []
    for c in chains(a.only):
        f = out / c / "summary.json"
        if not f.exists():
            continue
        s = json.loads(f.read_text(encoding="utf-8"))
        st = s.get("story", {})
        gf = s.get("guest_findings") if isinstance(s.get("guest_findings"), list) else []
        hf = s.get("host_findings") if isinstance(s.get("host_findings"), list) else []
        rows.append({"chain": c, "weight": weight(s), "softlocks": s.get("host_softlocks"), "missing": len(st.get("missing", [])),
                     "end_differs": len(st.get("end_differs", [])), "late": len(st.get("late", [])),
                     "guest": sorted({f["kind"] for f in gf}), "host": sorted({f["kind"] for f in hf}), "follow": s.get("guest_follow")})
    rows.sort(key=lambda r: -r["weight"])
    (out / "summary.json").write_text(json.dumps(rows, indent=2), encoding="utf-8")
    md = ["# Co-op pilot sweep", "", "| chain | weight | soft locks | stages missed | end differs | late | guest findings | host findings | apart (s) |", "|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        apart = (r["follow"] or {}).get("longest_apart_s", "")
        md.append(f"| {r['chain']} | {r['weight']} | {r['softlocks']} | {r['missing']} | {r['end_differs']} | {r['late']} | {', '.join(r['guest'])} | {', '.join(r['host'])} | {apart} |")
    (out / "summary.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"summary: {out / 'summary.md'} ({len(rows)} chains)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
