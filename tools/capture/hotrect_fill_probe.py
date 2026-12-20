#!/usr/bin/env python3
"""Repeatable staging and measurement probe for leaf <hotrect> solid-fill emission (#6791).

Follows tools/capture/README.md: stdlib-only, zero game data, zero verbatim vanilla XML,
and operates exclusively on an isolated staging copy never treated as the real install.

Workflow:
  1. Extract `menus/main/hud_main_menu.xml` from `Fallout - Misc.bsa` with
     `fnvtool bsa extract` into a separate staging directory.
  2. Inject the three made-up sibling probe tiles into that staging XML:
       python3 tools/capture/hotrect_fill_probe.py stage \\
           --bsa-hud <staging>/hud_main_menu.base.xml \\
           --out     <staging>/Data/menus/main/hud_main_menu.xml
  3. Launch FalloutNV.exe (1280x720 windowed) against the staging copy, enter
     GSDocMitchellHouse, and capture a 1280x720 PNG screenshot.
  4. Measure magenta pixel counts over each probe tile's bounding box:
       python3 tools/capture/hotrect_fill_probe.py measure <capture.png>
"""

from __future__ import annotations

import argparse
import struct
import sys
import zlib
from pathlib import Path

EXPECTED_WIDTH = 1280
EXPECTED_HEIGHT = 720

# Bounding boxes (left, top, right, bottom) in a 1280x720 windowed frame.
PROBE_RECTS: tuple[tuple[str, tuple[int, int, int, int]], ...] = (
    ("P6791_HotLeaf", (59, 495, 171, 533)),
    ("P6791_ImgCtrl", (358, 495, 470, 533)),
    ("P6791_RectCtrl", (208, 495, 321, 533)),
)

# Three made-up sibling probe tiles (no vanilla XML copied).
PROBE_SNIPPET = """
\t<rect name="P6791_ProbeGroup">
\t\t<visible> 1 </visible>
\t\t<locus> 1 </locus>
\t\t<x> 40 </x>
\t\t<y> 46 </y>
\t\t<width> 920 </width>
\t\t<height> 580 </height>
\t\t<depth> 90 </depth>
\t\t<hotrect name="P6791_HotLeaf">
\t\t\t<visible> 1 </visible>
\t\t\t<x> 20 </x>
\t\t\t<y> 480 </y>
\t\t\t<width> 120 </width>
\t\t\t<height> 40 </height>
\t\t\t<depth> 2 </depth>
\t\t\t<systemcolor> 0 </systemcolor>
\t\t\t<red> 255 </red>
\t\t\t<green> 0 </green>
\t\t\t<blue> 255 </blue>
\t\t\t<alpha> 255 </alpha>
\t\t</hotrect>
\t\t<rect name="P6791_RectCtrl">
\t\t\t<visible> 1 </visible>
\t\t\t<x> 180 </x>
\t\t\t<y> 480 </y>
\t\t\t<width> 120 </width>
\t\t\t<height> 40 </height>
\t\t\t<depth> 2 </depth>
\t\t\t<systemcolor> 0 </systemcolor>
\t\t\t<red> 255 </red>
\t\t\t<green> 0 </green>
\t\t\t<blue> 255 </blue>
\t\t\t<alpha> 255 </alpha>
\t\t</rect>
\t\t<image name="P6791_ImgCtrl">
\t\t\t<visible> 1 </visible>
\t\t\t<x> 340 </x>
\t\t\t<y> 480 </y>
\t\t\t<width> 120 </width>
\t\t\t<height> 40 </height>
\t\t\t<depth> 2 </depth>
\t\t\t<systemcolor> 0 </systemcolor>
\t\t\t<red> 255 </red>
\t\t\t<green> 0 </green>
\t\t\t<blue> 255 </blue>
\t\t\t<alpha> 255 </alpha>
\t\t</image>
\t</rect>
"""


def stage_xml(base_xml: str) -> str:
    """Inject the three made-up probe tiles right before the closing `</menu>` tag."""
    marker = "</menu>"
    idx = base_xml.lower().rfind(marker)
    if idx < 0:
        raise ValueError("input XML does not contain a closing </menu> tag")
    return base_xml[:idx] + PROBE_SNIPPET + base_xml[idx:]


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def decode_png_rgb(data: bytes) -> tuple[int, int, bytes]:
    """Decode an 8-bit non-interlaced RGB (type 2) or RGBA (type 6) PNG using stdlib only."""
    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("not a PNG file")
    pos = 8
    width = height = bit_depth = color_type = interlace = 0
    idat_parts: list[bytes] = []
    while pos + 8 <= len(data):
        length, ctype = struct.unpack(">I4s", data[pos : pos + 8])
        pos += 8
        chunk = data[pos : pos + length]
        pos += length + 4  # skip CRC
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _comp, _filt, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
        elif ctype == b"IDAT":
            idat_parts.append(chunk)
        elif ctype == b"IEND":
            break
    if bit_depth != 8 or interlace != 0 or color_type not in (2, 6):
        raise ValueError(
            f"unsupported PNG format (bit_depth={bit_depth}, color_type={color_type}, interlace={interlace})"
        )
    bpp = 3 if color_type == 2 else 4
    stride = width * bpp
    raw = zlib.decompress(b"".join(idat_parts))
    if len(raw) < height * (stride + 1):
        raise ValueError("truncated PNG image data")

    out = bytearray(width * height * 3)
    prev = bytearray(stride)
    src = 0
    dst = 0
    for _y in range(height):
        filt = raw[src]
        src += 1
        row = bytearray(raw[src : src + stride])
        src += stride
        if filt == 1:  # Sub
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif filt == 2:  # Up
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif filt == 3:  # Average
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif filt == 4:  # Paeth
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + _paeth(a, b, c)) & 0xFF
        elif filt != 0:
            raise ValueError(f"unsupported PNG filter type {filt}")
        if bpp == 3:
            out[dst : dst + width * 3] = row
            dst += width * 3
        else:
            for i in range(0, stride, 4):
                out[dst] = row[i]
                out[dst + 1] = row[i + 1]
                out[dst + 2] = row[i + 2]
                dst += 3
        prev = row
    return width, height, bytes(out)


def decode_bmp_rgb(data: bytes) -> tuple[int, int, bytes]:
    """Decode an uncompressed 24-bit or 32-bit BMP using stdlib only."""
    if len(data) < 54 or data[:2] != b"BM":
        raise ValueError("not a BMP file")
    pixel_offset = struct.unpack_from("<I", data, 10)[0]
    width, raw_height, _planes, bpp, compression = struct.unpack_from("<iiHHI", data, 18)
    if compression != 0 or bpp not in (24, 32):
        raise ValueError(f"unsupported BMP format (bpp={bpp}, compression={compression})")
    height = abs(raw_height)
    top_down = raw_height < 0
    bytes_per_px = bpp // 8
    row_stride = (width * bytes_per_px + 3) & ~3
    out = bytearray(width * height * 3)
    for y in range(height):
        src_y = y if top_down else (height - 1 - y)
        row_start = pixel_offset + src_y * row_stride
        dst = y * width * 3
        for x in range(width):
            p = row_start + x * bytes_per_px
            out[dst] = data[p + 2]
            out[dst + 1] = data[p + 1]
            out[dst + 2] = data[p]
            dst += 3
    return width, height, bytes(out)


def decode_image_rgb(path: Path) -> tuple[int, int, bytes]:
    data = path.read_bytes()
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return decode_png_rgb(data)
    if data.startswith(b"BM"):
        return decode_bmp_rgb(data)
    raise ValueError(f"unsupported image format (expected PNG or BMP): {path}")


def is_magenta(r: int, g: int, b: int) -> bool:
    return r >= 240 and g <= 15 and b >= 240


def measure_rgb(width: int, height: int, rgb: bytes) -> list[tuple[str, int, int, int]]:
    """Count non-black and magenta (R>=240, G<=15, B>=240) pixels over each probe tile's box."""
    if (width, height) != (EXPECTED_WIDTH, EXPECTED_HEIGHT):
        raise ValueError(
            f"expected {EXPECTED_WIDTH}x{EXPECTED_HEIGHT} screenshot, got {width}x{height}"
        )
    results: list[tuple[str, int, int, int]] = []
    for name, (x0, y0, x1, y1) in PROBE_RECTS:
        non_black = 0
        magenta = 0
        total = (x1 - x0) * (y1 - y0)
        for y in range(y0, y1):
            row_base = y * width * 3
            for x in range(x0, x1):
                i = row_base + x * 3
                r, g, b = rgb[i], rgb[i + 1], rgb[i + 2]
                if r or g or b:
                    non_black += 1
                if is_magenta(r, g, b):
                    magenta += 1
        results.append((name, non_black, magenta, total))
    return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_stage = sub.add_parser("stage", help="inject probe tiles into a staging hud_main_menu.xml")
    p_stage.add_argument("--bsa-hud", type=Path, required=True, help="extracted hud_main_menu.xml")
    p_stage.add_argument("--out", type=Path, required=True, help="output path in isolated staging dir")

    p_meas = sub.add_parser("measure", help="measure non-black and magenta pixel counts from a 1280x720 screenshot")
    p_meas.add_argument("screenshot", type=Path, help="1280x720 PNG or BMP capture")

    args = parser.parse_args(argv)
    if args.cmd == "stage":
        base = args.bsa_hud.read_text(encoding="utf-8", errors="replace")
        staged = stage_xml(base)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(staged, encoding="utf-8", newline="\n")
        print(f"staged {args.out}")
        return 0

    width, height, rgb = decode_image_rgb(args.screenshot)
    for name, non_black, magenta, total in measure_rgb(width, height, rgb):
        print(f"{name}: non_black={non_black}/{total} magenta={magenta}/{total}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
