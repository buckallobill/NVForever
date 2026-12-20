"""Synthetic unit tests for tools/capture/hotrect_fill_probe.py (no game files required)."""

from __future__ import annotations

import struct
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

CAPTURE_DIR = Path(__file__).resolve().parents[1]
if str(CAPTURE_DIR) not in sys.path:
    sys.path.insert(0, str(CAPTURE_DIR))

import hotrect_fill_probe as probe  # noqa: E402


def _make_png_chunk(ctype: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(ctype + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", crc)


def _encode_rgb_png(width: int, height: int, rgb: bytes) -> bytes:
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    raw = bytearray()
    stride = width * 3
    for y in range(height):
        raw.append(0)  # filter type 0 (None)
        raw.extend(rgb[y * stride : (y + 1) * stride])
    return (
        b"\x89PNG\r\n\x1a\n"
        + _make_png_chunk(b"IHDR", ihdr)
        + _make_png_chunk(b"IDAT", zlib.compress(bytes(raw), level=1))
        + _make_png_chunk(b"IEND", b"")
    )


class HotrectFillProbeTests(unittest.TestCase):
    def test_stage_injects_three_probe_tiles_before_closing_menu(self) -> None:
        base = '<menu name="SyntheticHud">\n\t<rect name="Placeholder"></rect>\n</menu>\n'
        staged = probe.stage_xml(base)
        for tile in ("P6791_HotLeaf", "P6791_RectCtrl", "P6791_ImgCtrl"):
            self.assertIn(tile, staged)
        self.assertLess(staged.index("P6791_ImgCtrl"), staged.rindex("</menu>"))

    def test_measure_counts_exact_magenta_pixels_on_synthetic_png(self) -> None:
        w, h = probe.EXPECTED_WIDTH, probe.EXPECTED_HEIGHT
        buf = bytearray(w * h * 3)
        for name, (x0, y0, x1, y1) in probe.PROBE_RECTS:
            if name in ("P6791_HotLeaf", "P6791_ImgCtrl"):
                for y in range(y0, y1):
                    row = y * w * 3
                    for x in range(x0, x1):
                        i = row + x * 3
                        buf[i] = 255
                        buf[i + 1] = 0
                        buf[i + 2] = 255
        png = _encode_rgb_png(w, h, bytes(buf))
        with tempfile.TemporaryDirectory() as tmp:
            shot = Path(tmp) / "synthetic.png"
            shot.write_bytes(png)
            dw, dh, drgb = probe.decode_image_rgb(shot)
            counts = {n: (nb, m, t) for n, nb, m, t in probe.measure_rgb(dw, dh, drgb)}
        self.assertEqual(counts["P6791_HotLeaf"], (4256, 4256, 4256))
        self.assertEqual(counts["P6791_ImgCtrl"], (4256, 4256, 4256))
        self.assertEqual(counts["P6791_RectCtrl"], (0, 0, 4294))


if __name__ == "__main__":
    unittest.main()
