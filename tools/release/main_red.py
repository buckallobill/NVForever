"""Is main's `ci` (or daily `release-tests`) red, since which merges, and the issue that says so (#7891).

    python tools/release/main_red.py status [--workflow ci|release-tests] [--repo OWNER/NVForever]
    python tools/release/main_red.py alarm  [--workflow ci|release-tests] --repo OWNER/NVForever

Main has a merge queue since 2026-12-31 (#9647), which tests pull requests together before
they land. A merge around the queue, or a check that passes only sometimes, can still turn
main red. This is what finds that:

- `status`, before merging anything: prints `main: green`, `main: red` or `main: unknown`
  with the run judged, and when red the last green commit and main's first-parent commits
  since it (the merges one of which broke it). Exit code 0 green, 1 red, 3 unknown.
  **While main is red only the fix is merged** (CLAUDE.md, "Pull requests").
- `alarm`, from `.github/workflows/main-red.yml` after each `ci` run on main (and from
  `.github/workflows/release-tests-red.yml` with `--workflow release-tests` after each
  daily `--release` test run): opens an issue on the first red run (one issue while it
  stays red; later red runs add a comment) and closes it with a comment on the next green one.

What is judged: for `ci`, the newest *completed* `ci` run for a push to main that ended in
success or failure; for `release-tests`, the newest completed scheduled or manual run on
main. Cancelled runs say nothing (a newer push replaces a run still waiting, #7890), and
a docs-only push starts none.

GitHub is read through the `gh` CLI (GH_TOKEN) and the history through `git`, from the
repository root. Standard library only. The pure parts are tested in tests/test_main_red.py.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass

TITLE = "CI: main is red"
RELEASE_TESTS_TITLE = "CI: daily release-tests failed"
RELEASE_TESTS_MARKER = "<!-- nvf-alarm:release-tests -->"
# A run with one of these conclusions is a verdict; anything else (cancelled, skipped,
# neutral, stale, action_required) is not.
RED = {"failure", "timed_out", "startup_failure"}
GREEN = {"success"}
MOST_COMMITS = 120


@dataclass(frozen=True)
class Target:
    name: str
    workflow_file: str
    aggregate_job: str
    events: tuple[str, ...]
    title: str
    merge_freeze: bool
    marker: str | None = None


TARGETS: dict[str, Target] = {
    "ci": Target(
        name="ci",
        workflow_file="ci.yml",
        aggregate_job="ci",
        events=("push",),
        title=TITLE,
        merge_freeze=True,
    ),
    "release-tests": Target(
        name="release-tests",
        workflow_file="release-tests.yml",
        aggregate_job="release-tests",
        events=("schedule", "workflow_dispatch"),
        title=RELEASE_TESTS_TITLE,
        merge_freeze=False,
        marker=RELEASE_TESTS_MARKER,
    ),
}
DEFAULT_TARGET = TARGETS["ci"]


@dataclass
class State:
    colour: str  # "green", "red" or "unknown"
    run: dict | None = None  # the run judged (the newest verdict)
    first_red: dict | None = None  # the oldest red run after the last green one
    last_green: dict | None = None


def judge(runs: list[dict]) -> State:
    """`runs`: completed workflow runs on main, newest first."""
    verdicts = [r for r in runs if r.get("conclusion") in RED | GREEN]
    if not verdicts:
        return State("unknown")
    newest = verdicts[0]
    if newest["conclusion"] in GREEN:
        return State("green", newest, None, newest)
    first_red = newest
    last_green = None
    for r in verdicts[1:]:
        if r["conclusion"] in GREEN:
            last_green = r
            break
        first_red = r
    return State("red", newest, first_red, last_green)


def short(sha: str) -> str:
    return sha[:10]


def filter_target_runs(runs: list[dict], target: Target = DEFAULT_TARGET) -> list[dict]:
    """Keep only runs matching `target.events` (when `event` is present)."""
    return [r for r in runs if r.get("event") in target.events]


def red_text(
    state: State,
    failed_jobs: list[str],
    commits: list[tuple[str, str]],
    repo: str,
    target: Target = DEFAULT_TARGET,
) -> str:
    """The issue's body (and the comment on a later red run)."""
    run = state.run
    out = [f"`{target.name}` failed on main at `{short(run['head_sha'])}`: {run['html_url']}", ""]
    if failed_jobs:
        out += ["Failed jobs: " + ", ".join(failed_jobs) + ".", ""]
    if state.last_green:
        g = state.last_green
        out += [f"Last green run: `{short(g['head_sha'])}` ({g['html_url']}).", ""]
        if commits:
            out += [f"Main's first-parent commits since then ({len(commits)}), newest first; one of them, or two "
                    "of them together, broke it:", ""]
            out += [f"- {short(sha)} {subject}" for sha, subject in commits[:MOST_COMMITS]]
            if len(commits) > MOST_COMMITS:
                out.append(f"- and {len(commits) - MOST_COMMITS} more")
            out.append("")
    else:
        out += ["No green run is among the recent ones, so the range of merges is not known.", ""]
    if target.merge_freeze:
        out += ["**While this issue is open, only the fix is merged** (CLAUDE.md, \"Pull requests\"; "
                f"`python tools/release/main_red.py status --repo {repo}`). It closes itself on the next green run."]
    else:
        out += [f"This daily `--release` check does not block normal pull-request merges or nightly builds, "
                f"but should be investigated before the next stable release "
                f"(`python tools/release/main_red.py status --workflow {target.name} --repo {repo}`). "
                f"It closes itself on the next green `{target.name}` run on `main`."]
    if target.marker:
        out += ["", target.marker]
    return "\n".join(out) + "\n"


def status_lines(
    state: State,
    commits: list[tuple[str, str]],
    target: Target = DEFAULT_TARGET,
) -> list[str]:
    prefix = "main" if target.name == "ci" else target.name
    if state.colour == "unknown":
        kind = "for a push to main" if target.name == "ci" else "on main"
        return [f"{prefix}: unknown (no finished {target.name} run {kind} among the recent ones)"]
    run = state.run
    out = [f"{prefix}: {state.colour} at {short(run['head_sha'])} ({run['html_url']})"]
    if state.colour == "red":
        if state.last_green:
            out.append(f"last green: {short(state.last_green['head_sha'])}; first-parent commits since ({len(commits)}):")
            out += [f"  {short(sha)} {subject}" for sha, subject in commits[:MOST_COMMITS]]
        if target.merge_freeze:
            out.append("merge only the fix until main is green again")
        else:
            out.append(f"investigate {target.name} failure before the next stable release")
    return out


def alarm_plan(state: State, open_issue: int | None) -> str:
    """What `alarm` does: "open", "comment", "close" or "nothing"."""
    if state.colour == "red":
        return "comment" if open_issue else "open"
    if state.colour == "green" and open_issue:
        return "close"
    return "nothing"


# ---------------------------------------------------------------- the I/O around them

def gh(*args: str) -> str:
    p = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8")
    if p.returncode != 0:
        sys.stderr.write(p.stderr)
        raise SystemExit(f"gh {' '.join(args[:3])} failed")
    return p.stdout


def recent_runs(repo: str, target: Target = DEFAULT_TARGET) -> list[dict]:
    """Return up to the 100 newest completed runs on `main` matching `target.events`.
    (`release-tests.yml` defines only `schedule` and `workflow_dispatch`, so all its
    completed `main` runs are eligible within that 100-run window.)"""
    query = "branch=main&status=completed&per_page=100"
    if len(target.events) == 1:
        query = f"branch=main&event={target.events[0]}&status=completed&per_page=100"
    path = f"repos/{repo}/actions/workflows/{target.workflow_file}/runs?{query}"
    runs = json.loads(gh("api", path)).get("workflow_runs", [])
    return runs if len(target.events) == 1 else filter_target_runs(runs, target)


def failed_jobs(repo: str, run_id: int, target: Target = DEFAULT_TARGET) -> list[str]:
    jobs = json.loads(gh("api", f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")).get("jobs", [])
    return [j["name"] for j in jobs if j.get("conclusion") in RED and j["name"] != target.aggregate_job]


def commits_since(green: str, red: str) -> list[tuple[str, str]]:
    """Main's first-parent commits after `green` up to `red`; empty when git cannot say
    (a shallow checkout, a commit not fetched)."""
    p = subprocess.run(["git", "log", "--first-parent", "--format=%H%x1f%s", f"{green}..{red}"],
                       capture_output=True, text=True, encoding="utf-8")
    if p.returncode != 0:
        return []
    return [tuple(line.split("\x1f", 1)) for line in p.stdout.splitlines() if "\x1f" in line]


def is_generated_alarm(issue: dict, target: Target = DEFAULT_TARGET) -> bool:
    """Whether an open GitHub issue matches this target's generated alarm."""
    title = issue.get("title") or ""
    if not target.marker:
        return title.startswith(target.title)
    expected = re.fullmatch(rf"{re.escape(target.title)} since [0-9a-f]{{10}}", title)
    return bool(expected) and target.marker in (issue.get("body") or "")


def open_alarm(repo: str, target: Target = DEFAULT_TARGET) -> int | None:
    fields = "number,title,body" if target.marker else "number,title"
    found = json.loads(gh("issue", "list", "--repo", repo, "--state", "open", "--search", f'"{target.title}" in:title',
                          "--json", fields, "--limit", "20"))
    numbers = [i["number"] for i in found if is_generated_alarm(i, target)]
    return min(numbers) if numbers else None


def default_repo() -> str:
    return gh("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner").strip()


def gathered(repo: str, target: Target = DEFAULT_TARGET) -> tuple[State, list[tuple[str, str]]]:
    state = judge(recent_runs(repo, target))
    commits = []
    if state.colour == "red" and state.last_green:
        commits = commits_since(state.last_green["head_sha"], state.run["head_sha"])
    return state, commits


def cmd_status(a: argparse.Namespace) -> int:
    target = TARGETS[a.workflow]
    state, commits = gathered(a.repo or default_repo(), target)
    print("\n".join(status_lines(state, commits, target)))
    return {"green": 0, "red": 1, "unknown": 3}[state.colour]


def cmd_alarm(a: argparse.Namespace) -> int:
    target = TARGETS[a.workflow]
    state, commits = gathered(a.repo, target)
    issue = open_alarm(a.repo, target)
    plan = alarm_plan(state, issue)
    label = "main" if target.name == "ci" else target.name
    print(f"{label}: {state.colour}; alarm: {plan}" + (f" (#{issue})" if issue else ""))
    if plan in ("open", "comment"):
        body = red_text(state, failed_jobs(a.repo, state.run["id"], target), commits, a.repo, target)
        if plan == "open":
            title = f"{target.title} since {short(state.first_red['head_sha'])}"
            print(gh("issue", "create", "--repo", a.repo, "--title", title, "--label", "github_actions",
                     "--body", body).strip())
        else:
            gh("issue", "comment", str(issue), "--repo", a.repo, "--body", "Still red.\n\n" + body)
    elif plan == "close":
        run = state.run
        gh("issue", "close", str(issue), "--repo", a.repo, "--comment",
           f"Green again at `{short(run['head_sha'])}`: {run['html_url']}")
    return 0


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    p = argparse.ArgumentParser(prog="main_red", description=__doc__.split("\n\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("status")
    s.add_argument("--repo", help="OWNER/NAME (default: this checkout's repository)")
    s.add_argument("--workflow", choices=tuple(TARGETS), default="ci",
                   help="workflow to inspect (default: ci)")
    s.set_defaults(fn=cmd_status)
    s = sub.add_parser("alarm")
    s.add_argument("--repo", required=True)
    s.add_argument("--workflow", choices=tuple(TARGETS), default="ci",
                   help="workflow to inspect (default: ci)")
    s.set_defaults(fn=cmd_alarm)
    a = p.parse_args(argv)
    return a.fn(a)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
