"""Check the GitHub workflows' token permissions and action pins (#1999).

Rules, for every file in .github/workflows:

- the workflow's own `permissions:` (before `jobs:`) gives `contents: read` and writes
  nothing, so a job holds a token that can write only where it says so itself;
- a job's `contents: write` is allowed only in a job named in WRITERS (release.yml's
  publish job, which creates the release), and any other write only where
  OTHER_WRITERS names the job and the permission (main-red.yml's alarm: `issues`);
- every action outside GitHub's own `actions/` owner is pinned to a full 40-character
  commit SHA, with its tag or branch in a comment after it (`@<sha> # v2`), which
  Dependabot reads and updates with the SHA;
- every `toolchain:` given to a Rust toolchain step names the version in the root
  `rust-toolchain.toml` (#7907), so CI, releases and nightlies build with the compiler
  the pull requests were checked with, never a floating `stable`. A job in
  OTHER_TOOLCHAINS names its own version instead, and must also set RUSTUP_TOOLCHAIN to
  it, since rustup would otherwise follow the file.

Standard library only (no YAML parser): the workflows are read line by line by their
indentation, which is all these rules need. Run from the repository root:

    python tools/release/check_workflows.py

It prints one line per problem and exits 1 if there is any.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

# (workflow file name, job) pairs that may hold `contents: write`.
WRITERS = {("release.yml", "publish")}
# (workflow file name, job, permission) triples that may write something else: the alarms
# for a red main (#7891) or daily release-tests failure (#10939) open, comment on and close
# their issues.
OTHER_WRITERS = {
    ("main-red.yml", "alarm", "issues"),
    ("release-tests-red.yml", "alarm", "issues"),
}
# Owners whose actions may stay on a tag (GitHub's own).
FIRST_PARTY = {"actions"}

USES = re.compile(r"^\s*(?:-\s+)?uses:\s*([^\s#]+)\s*(?:#\s*(\S.*))?$")
SHA = re.compile(r"^[0-9a-f]{40}$")
KEY = re.compile(r"^( *)([A-Za-z0-9_-]+):\s*(.*?)\s*$")
TOOLCHAIN = re.compile(r"^\s*toolchain:\s*[\"']?([^\"'#\s]+)[\"']?\s*(?:#.*)?$")
RUSTUP_ENV = re.compile(r"^\s*RUSTUP_TOOLCHAIN:\s*[\"']?([^\"'#\s]+)[\"']?\s*(?:#.*)?$")
JOB = re.compile(r"^  ([A-Za-z0-9_-]+):\s*(?:#.*)?$")
# (workflow, job): the version it builds with instead of the pinned one, and only that.
# codemod-wasm compares its output byte for byte with tracked Wasm built by this version.
OTHER_TOOLCHAINS = {("ci.yml", "codemod-wasm"): "1.100.1"}
CHANNEL = re.compile(r"^\s*channel\s*=\s*\"([^\"]+)\"\s*(?:#.*)?$", re.M)


def pinned_toolchain(root: Path) -> str | None:
    """The `channel` of the root rust-toolchain.toml, or None when there is none."""
    f = root / "rust-toolchain.toml"
    if not f.is_file():
        return None
    m = CHANNEL.search(f.read_text(encoding="utf-8"))
    return m.group(1) if m else None


def toolchain_problems(name: str, text: str, pinned: str | None) -> list[str]:
    """Each `toolchain:` in workflow `name` that is not the pinned version (#7907)."""
    out: list[str] = []
    job: str | None = None
    overrides: set[str] = set()  # the OTHER_TOOLCHAINS jobs that set RUSTUP_TOOLCHAIN
    others: dict[str, int] = {}  # those that name a `toolchain:`, and its line
    for n, raw in enumerate(text.splitlines(), 1):
        j = JOB.match(raw)
        if j:
            job = j.group(1)
        other = OTHER_TOOLCHAINS.get((name, job or ""))
        e = RUSTUP_ENV.match(raw)
        if e:
            wanted = other or pinned
            if e.group(1) != wanted:
                out.append(f"{name}:{n}: RUSTUP_TOOLCHAIN {e.group(1)!r}, not {wanted!r}")
            elif other is not None and job is not None:
                overrides.add(job)
            continue
        m = TOOLCHAIN.match(raw)
        if not m:
            continue
        if other is not None and job is not None:
            others[job] = n
            if m.group(1) != other:
                out.append(f"{name}:{n}: toolchain {m.group(1)!r}, not {other!r} as OTHER_TOOLCHAINS names for {job}")
        elif pinned is None:
            out.append(f"{name}:{n}: toolchain {m.group(1)!r}, but rust-toolchain.toml names no channel")
        elif m.group(1) != pinned:
            out.append(f"{name}:{n}: toolchain {m.group(1)!r}, not {pinned!r} as rust-toolchain.toml names")
    for j, n in others.items():
        if j not in overrides:
            out.append(f"{name}:{n}: job {j} has its own toolchain but does not set RUSTUP_TOOLCHAIN to it")
    return out


def problems_in(name: str, text: str) -> list[str]:
    """The rule breaks in workflow `name` (its file name) with contents `text`."""
    out: list[str] = []
    top_perms: dict[str, str] | None = None
    section: str | None = None  # the top-level key the line is under
    job: str | None = None
    perms_at: int | None = None  # indentation of the `permissions:` block being read
    perms: dict[str, str] = {}
    job_perms: dict[str, dict[str, str]] = {}

    def close_perms() -> None:
        nonlocal perms_at, perms, top_perms
        if perms_at is None:
            return
        if perms_at == 0:
            top_perms = perms
        elif job is not None:
            job_perms[job] = perms
        perms_at, perms = None, {}

    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.split(" #")[0] if "uses:" not in raw else raw
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        m = USES.match(raw)
        if m:
            ref, comment = m.group(1), m.group(2)
            if not ref.startswith(("./", "docker://")) and "@" in ref:
                action, _, pin = ref.partition("@")
                owner = action.split("/")[0]
                if owner not in FIRST_PARTY:
                    if not SHA.match(pin):
                        out.append(f"{name}:{n}: {action} is pinned to {pin!r}, not a commit SHA")
                    elif not comment:
                        out.append(f"{name}:{n}: {action}@{pin[:7]}… has no '# <tag>' comment")
            continue
        k = KEY.match(line)
        if not k:
            continue
        indent, key, value = len(k.group(1)), k.group(2), k.group(3)
        if perms_at is not None and indent <= perms_at:
            close_perms()
        if indent == 0:
            section, job = key, None
        elif section == "jobs" and indent == 2:
            job = key
        if key == "permissions" and (indent == 0 or (section == "jobs" and indent == 4)):
            if value:  # `permissions: read-all` / `write-all` / `{}`
                perms_at, perms = indent, {"*": value}
                close_perms()
            else:
                perms_at, perms = indent, {}
            continue
        if perms_at is not None and indent > perms_at:
            perms[key] = value
    close_perms()

    if top_perms is None:
        out.append(f"{name}: no workflow-level permissions (the token would get the repository's default)")
    else:
        writes = sorted(k for k, v in top_perms.items() if "write" in v)
        if writes:
            out.append(f"{name}: the workflow's permissions write {', '.join(writes)}; give write to the job that needs it")
        if top_perms.get("contents") != "read":
            out.append(f"{name}: the workflow's permissions do not give contents: read")
    for j, p in sorted(job_perms.items()):
        for k, v in sorted(p.items()):
            if "write" in v and not (k == "contents" and (name, j) in WRITERS) and (name, j, k) not in OTHER_WRITERS:
                out.append(f"{name}: job {j} writes {k}, and is not listed in WRITERS")
    return out


def main(root: Path) -> int:
    files = sorted((root / ".github" / "workflows").glob("*.yml"))
    if not files:
        print(f"no workflows under {root / '.github' / 'workflows'}")
        return 1
    pinned = pinned_toolchain(root)
    if pinned is None:
        print("rust-toolchain.toml: missing, or it names no channel (#7907)")
        return 1
    found = []
    for f in files:
        text = f.read_text(encoding="utf-8")
        found += problems_in(f.name, text) + toolchain_problems(f.name, text, pinned)
    for p in found:
        print(p)
    print(f"workflows: {len(files)} checked, {len(found)} problem(s)")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]) if len(sys.argv) > 1 else Path.cwd()))
