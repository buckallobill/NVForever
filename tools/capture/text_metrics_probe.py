#!/usr/bin/env python3
"""Clean-room repeatable probe helper for empty <text> and <zoom> UI tile metrics.

Stages synthetic P6856_* text tiles into an isolated staging copy of
hud_main_menu.xml, emits a read-only OBScript snippet querying GetUIFloat, and
parses captured console/probe output into canonical summary lines.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

PROBE_MARKER = "<!-- Synthetic P6856 text metrics probe tiles -->"

SYNTHETIC_TILES_XML = f"""{PROBE_MARKER}
<text name="P6856_EmptyText">
\t<string></string>
\t<font>3</font>
\t<x>100</x>
\t<y>90</y>
\t<red>255</red>
\t<green>255</green>
\t<blue>255</blue>
\t<alpha>255</alpha>
\t<depth>50</depth>
\t<visible>&true;</visible>
</text>
<text name="P6856_FullText">
\t<string>A</string>
\t<font>3</font>
\t<x>100</x>
\t<y>140</y>
\t<red>255</red>
\t<green>255</green>
\t<blue>255</blue>
\t<alpha>255</alpha>
\t<depth>50</depth>
\t<visible>&true;</visible>
</text>
<text name="P6856_Zoom50">
\t<string>ZOOMTEST</string>
\t<font>3</font>
\t<zoom>50</zoom>
\t<x>100</x>
\t<y>220</y>
\t<red>255</red>
\t<green>255</green>
\t<blue>0</blue>
\t<alpha>255</alpha>
\t<depth>50</depth>
\t<visible>&true;</visible>
</text>
<text name="P6856_Zoom100">
\t<string>ZOOMTEST</string>
\t<font>3</font>
\t<zoom>100</zoom>
\t<x>100</x>
\t<y>310</y>
\t<red>255</red>
\t<green>0</green>
\t<blue>255</blue>
\t<alpha>255</alpha>
\t<depth>50</depth>
\t<visible>&true;</visible>
</text>
<text name="P6856_Zoom200">
\t<string>ZOOMTEST</string>
\t<font>3</font>
\t<zoom>200</zoom>
\t<x>100</x>
\t<y>430</y>
\t<red>0</red>
\t<green>255</green>
\t<blue>255</blue>
\t<alpha>255</alpha>
\t<depth>50</depth>
\t<visible>&true;</visible>
</text>
"""

TILE_NAMES = (
    "P6856_EmptyText",
    "P6856_FullText",
    "P6856_Zoom50",
    "P6856_Zoom100",
    "P6856_Zoom200",
)

_ALIAS_TO_TILE = {
    "P6856_EmptyText": "P6856_EmptyText",
    "EmptyText": "P6856_EmptyText",
    "P6856_FullText": "P6856_FullText",
    "FullText": "P6856_FullText",
    "P6856_Zoom50": "P6856_Zoom50",
    "Zoom50": "P6856_Zoom50",
    "P6856_Zoom100": "P6856_Zoom100",
    "Zoom100": "P6856_Zoom100",
    "P6856_Zoom200": "P6856_Zoom200",
    "Zoom200": "P6856_Zoom200",
}

_LINE_RE = re.compile(
    r"(?:P34\|P4\|)?(?P<tile>P6856_(?:EmptyText|FullText|Zoom50|Zoom100|Zoom200)|EmptyText|FullText|Zoom50|Zoom100|Zoom200)"
    r"\s+w=(?P<w>-?\d+(?:\.\d+)?)\s+h=(?P<h>-?\d+(?:\.\d+)?)\s+zoom=(?P<zoom>-?\d+(?:\.\d+)?)"
)


def inject_synthetic_tiles(hud_xml_text: str) -> str:
    """Insert synthetic P6856_* tiles immediately before the closing </menu> tag."""
    if PROBE_MARKER in hud_xml_text or "P6856_EmptyText" in hud_xml_text:
        raise ValueError("input hud_main_menu.xml already contains synthetic P6856 tiles")
    close_idx = hud_xml_text.lower().rfind("</menu>")
    if close_idx == -1:
        raise ValueError("expected </menu> closing tag in hud_main_menu.xml")
    prefix = hud_xml_text[:close_idx]
    if prefix and not prefix.endswith("\n"):
        prefix += "\n"
    return prefix + SYNTHETIC_TILES_XML + hud_xml_text[close_idx:]


def generate_obscript() -> str:
    """Return a read-only OBScript UDF querying GetUIFloat on the synthetic P6856_* tiles."""
    lines = ["begin Function {}"]
    for tile in TILE_NAMES:
        lines.append(
            f'  PrintToConsole "{tile} w=%f h=%f zoom=%f" '
            f'(GetUIFloat "HUDMainMenu/{tile}/width") '
            f'(GetUIFloat "HUDMainMenu/{tile}/height") '
            f'(GetUIFloat "HUDMainMenu/{tile}/zoom")'
        )
    lines.append("end")
    return "\n".join(lines) + "\n"


def stage(input_xml: Path, output_xml: Path, script_out: Path | None = None) -> str:
    """Write staged hud_main_menu.xml (and optional OBScript UDF) and return the OBScript."""
    raw = input_xml.read_text(encoding="utf-8")
    staged_xml = inject_synthetic_tiles(raw)
    output_xml.parent.mkdir(parents=True, exist_ok=True)
    output_xml.write_text(staged_xml, encoding="utf-8", newline="\n")
    script = generate_obscript()
    if script_out is not None:
        script_out.parent.mkdir(parents=True, exist_ok=True)
        script_out.write_text(script, encoding="utf-8", newline="\n")
    return script


def parse_lines(text: str) -> list[str]:
    """Parse captured probe lines and return canonical formatted lines in tile order."""
    found: dict[str, tuple[float, float, float]] = {}
    for raw_line in text.splitlines():
        match = _LINE_RE.search(raw_line)
        if not match:
            continue
        tile = _ALIAS_TO_TILE[match.group("tile")]
        found[tile] = (
            float(match.group("w")),
            float(match.group("h")),
            float(match.group("zoom")),
        )
    missing = [tile for tile in TILE_NAMES if tile not in found]
    if missing:
        raise ValueError(f"missing probe readings for: {', '.join(missing)}")
    return [
        f"{tile} w={found[tile][0]:.6f} h={found[tile][1]:.6f} zoom={found[tile][2]:.6f}"
        for tile in TILE_NAMES
    ]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)

    sp_stage = sub.add_parser("stage", help="Stage synthetic P6856_* tiles into an isolated hud_main_menu.xml copy.")
    sp_stage.add_argument("--input-xml", type=Path, required=True, help="Source extracted hud_main_menu.xml inside an isolated staging dir.")
    sp_stage.add_argument("--output-xml", type=Path, required=True, help="Destination staged hud_main_menu.xml.")
    sp_stage.add_argument("--script-out", type=Path, default=None, help="Optional output path for the synthetic OBScript UDF.")

    sp_parse = sub.add_parser("parse", help="Parse captured console/probe output into canonical summary lines.")
    sp_parse.add_argument("--input", type=Path, required=True, help="Captured console/probe text file.")

    args = ap.parse_args(argv)
    try:
        if args.cmd == "stage":
            script = stage(args.input_xml, args.output_xml, args.script_out)
            sys.stdout.write(script)
            return 0
        if args.cmd == "parse":
            lines = parse_lines(args.input.read_text(encoding="utf-8", errors="replace"))
            sys.stdout.write("\n".join(lines) + "\n")
            return 0
    except (OSError, ValueError) as exc:
        sys.stderr.write(f"error: {exc}\n")
        return 1
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
