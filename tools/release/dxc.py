#!/usr/bin/env python3
"""DXC, Microsoft's DirectX shader compiler, for the Windows packages (#10259).

The game gives DX12's shaders to DXC when `dxcompiler.dll` is beside its exe, to Windows'
own FXC otherwise (engine/vendor/bevy_render/src/settings.rs `dx12_compiler_choice`).
Microsoft's ready-made DLL is not shipped (its licence could not be confirmed, #10259):
`.github/workflows/dxc.yml` builds it from the NCSA-licensed source at the tag and commit
pinned in tools/release/dxc/dxc.json, and release.yml and nightly.yml put it in the zip when
it is there and matches the checksum pinned beside them.

    python tools/release/dxc.py pin                          # tag= and commit= lines
    python tools/release/dxc.py artifact --src SRC --build BUILD --out DIR
    python tools/release/dxc.py fetch --url URL --into DIR
    python tools/release/dxc.py stage --from DIR --into PACKAGE [--require]

- `artifact` (dxc.yml): the one dxcompiler.dll under BUILD, LICENSE.TXT and
  ThirdPartyNotices.txt from SRC, dxcompiler.dll.sha256 and BUILD-INFO.txt, into DIR.
- `fetch` (release, nightly): downloads the zip of that artifact and unpacks those files
  alone, flat, into DIR. Nothing else in the zip is written.
- `stage` (release, nightly): checks DIR's dxcompiler.dll against the pinned checksum and
  copies it beside the programs with its licence texts (DXC-LICENSE.TXT,
  DXC-ThirdPartyNotices.txt), and names them in THIRD-PARTY-LICENSES.txt. No DLL there:
  says so and ships without it (DX12 on FXC, as before), or fails with --require. A DLL
  that does not match, or that comes without its licence texts: fails.

Messages are GitHub annotations (`::error::`, `::warning::`, `::notice::`). Standard
library only. Tested in tests/test_dxc.py.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PIN = ROOT / "tools" / "release" / "dxc" / "dxc.json"
DLL = "dxcompiler.dll"
LICENCES = {"LICENSE.TXT": "DXC-LICENSE.TXT", "ThirdPartyNotices.txt": "DXC-ThirdPartyNotices.txt"}
SUM = DLL + ".sha256"
INFO = "BUILD-INFO.txt"
ARTIFACT_FILES = (DLL, SUM, INFO, *LICENCES)


class Fail(Exception):
    """A problem that stops the step; its text is the annotation."""


def say(kind: str, text: str) -> None:
    print(f"::{kind} title=DXC::{text}", flush=True)


def load_pin(path: Path = PIN) -> dict:
    pin = json.loads(path.read_text(encoding="utf-8"))
    commit = pin.get("commit") or ""
    if len(commit) != 40 or any(c not in "0123456789abcdef" for c in commit):
        raise Fail(f"{path}: commit must be a full 40-character commit id, not {commit!r}")
    want = pin.get("dxcompiler_sha256")
    if want is not None and (len(want) != 64 or any(c not in "0123456789abcdef" for c in want)):
        raise Fail(f"{path}: dxcompiler_sha256 must be null or 64 lower-case hex digits, not {want!r}")
    return pin


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def cmd_pin(pin: dict) -> None:
    print(f"tag={pin['tag']}")
    print(f"commit={pin['commit']}")


def make_artifact(src: Path, build: Path, out: Path, pin: dict, info: str = "") -> str:
    found = sorted(p for p in build.rglob(DLL) if p.is_file())
    if len(found) != 1:
        raise Fail(f"expected one {DLL} under {build}, found {len(found)}: {', '.join(map(str, found)) or 'none'}")
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy2(found[0], out / DLL)
    for name in LICENCES:
        if not (src / name).is_file():
            raise Fail(f"{src / name} is missing: the DLL is not kept without its licence texts")
        shutil.copy2(src / name, out / name)
    digest = sha256(out / DLL)
    (out / SUM).write_text(f"{digest}  {DLL}\n", encoding="utf-8")
    (out / INFO).write_text(
        f"dxcompiler.dll built from microsoft/DirectXShaderCompiler {pin['tag']} at {pin['commit']}\n"
        f"by .github/workflows/dxc.yml (NVForever #10259); licence texts from the same source.\n"
        f"sha256 {digest}\n{info}", encoding="utf-8")
    say("notice", f"{DLL} {digest} ({(out / DLL).stat().st_size} bytes) from {found[0]}")
    return digest


def fetch(url: str, into: Path) -> None:
    into.mkdir(parents=True, exist_ok=True)
    tmp = into / "dxc-download.zip"
    try:
        with urllib.request.urlopen(url) as r, tmp.open("wb") as f:  # noqa: S310 - the owner's own variable
            shutil.copyfileobj(r, f)
        with zipfile.ZipFile(tmp) as z:
            members = {Path(n).name: n for n in z.namelist() if not n.endswith("/")}
            for name in ARTIFACT_FILES:
                if name in members:
                    with z.open(members[name]) as src, (into / name).open("wb") as dst:
                        shutil.copyfileobj(src, dst)
    except (OSError, ValueError, zipfile.BadZipFile) as e:
        raise Fail(f"could not fetch DXC from {url}: {e}") from e
    finally:
        tmp.unlink(missing_ok=True)


def stage(frm: Path, into: Path, pin: dict, require: bool = False) -> bool:
    """Copies DXC into the package; True when it was shipped."""
    want = pin.get("dxcompiler_sha256")
    dll = frm / DLL
    if not dll.is_file():
        if want is None:
            text = f"no {DLL} checksum is pinned in tools/release/dxc/dxc.json yet: the package ships without DXC, DX12 uses FXC"
        else:
            text = f"{DLL} was not found in {frm}: the package ships WITHOUT DXC, DX12 uses FXC (pinned {want[:12]}…)"
        if require:
            raise Fail(text)
        say("warning", text)
        return False
    got = sha256(dll)
    if want is None:
        raise Fail(f"{dll} is there ({got}) but tools/release/dxc/dxc.json pins no checksum: not shipped unchecked")
    if got != want:
        raise Fail(f"{dll} does not match the pinned checksum: {got}, pinned {want}")
    for name in LICENCES:
        if not (frm / name).is_file():
            raise Fail(f"{frm / name} is missing: {DLL} is not shipped without its licence texts")
    shutil.copy2(dll, into / DLL)
    for name, shipped in LICENCES.items():
        shutil.copy2(frm / name, into / shipped)
    notices = into / "THIRD-PARTY-LICENSES.txt"
    if notices.is_file():
        with notices.open("a", encoding="utf-8") as f:
            f.write(
                "\n\n" + "=" * 78 + "\n"
                f"dxcompiler.dll: the DirectX Shader Compiler, built by NVForever from the source of\n"
                f"https://github.com/microsoft/DirectXShaderCompiler at {pin['tag']} ({pin['commit']}),\n"
                f"University of Illinois/NCSA Open Source License. Its licence and third-party notices\n"
                f"are the files DXC-LICENSE.TXT and DXC-ThirdPartyNotices.txt beside it.\n")
    say("notice", f"{DLL} {got} shipped with its licence texts")
    return True


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("pin")
    a = sub.add_parser("artifact")
    a.add_argument("--src", type=Path, required=True)
    a.add_argument("--build", type=Path, required=True)
    a.add_argument("--out", type=Path, required=True)
    a.add_argument("--info", default="")
    f = sub.add_parser("fetch")
    f.add_argument("--url", required=True)
    f.add_argument("--into", type=Path, required=True)
    s = sub.add_parser("stage")
    s.add_argument("--from", dest="frm", type=Path, required=True)
    s.add_argument("--into", type=Path, required=True)
    s.add_argument("--require", action="store_true")
    for p in (a, s):
        p.add_argument("--pin", type=Path, default=PIN)
    args = ap.parse_args(argv)
    try:
        pin = load_pin(getattr(args, "pin", PIN))
        if args.cmd == "pin":
            cmd_pin(pin)
        elif args.cmd == "artifact":
            make_artifact(args.src, args.build, args.out, pin, args.info)
        elif args.cmd == "fetch":
            fetch(args.url, args.into)
        else:
            stage(args.frm, args.into, pin, args.require)
    except Fail as e:
        say("error", str(e))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
