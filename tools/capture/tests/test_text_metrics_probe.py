"""Synthetic tests for tools/capture/text_metrics_probe.py; no game data or runs."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import text_metrics_probe as probe  # noqa: E402


SYNTHETIC_MENU_XML = '<menu name="HUDMainMenu">\n\t<rect name="Dummy"/>\n</menu>\n'


class TextMetricsProbeTests(unittest.TestCase):
    def test_stage_injects_synthetic_tiles_and_emits_obscript(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "hud_main_menu.xml"
            dst = root / "staged" / "hud_main_menu.xml"
            gek = root / "staged" / "probe.gek"
            src.write_text(SYNTHETIC_MENU_XML, encoding="utf-8")

            out = io.StringIO()
            with redirect_stdout(out):
                rc = probe.main(["stage", "--input-xml", str(src), "--output-xml", str(dst), "--script-out", str(gek)])
            self.assertEqual(rc, 0)

            staged = dst.read_text(encoding="utf-8")
            self.assertIn('<rect name="Dummy"/>', staged)
            self.assertTrue(staged.rstrip().endswith("</menu>"))
            for name in probe.TILE_NAMES:
                self.assertIn(f'<text name="{name}">', staged)
            self.assertIn("<string></string>", staged)
            self.assertIn("<string>A</string>", staged)
            self.assertIn("<zoom>50</zoom>", staged)
            self.assertIn("<zoom>100</zoom>", staged)
            self.assertIn("<zoom>200</zoom>", staged)

            script = gek.read_text(encoding="utf-8")
            self.assertEqual(out.getvalue(), script)
            self.assertIn("begin Function {}", script)
            for name in probe.TILE_NAMES:
                self.assertIn(f'PrintToConsole "{name} w=%f h=%f zoom=%f"', script)
                self.assertIn(f'GetUIFloat "HUDMainMenu/{name}/width"', script)
                self.assertIn(f'GetUIFloat "HUDMainMenu/{name}/height"', script)
                self.assertIn(f'GetUIFloat "HUDMainMenu/{name}/zoom"', script)

            with self.assertRaises(ValueError):
                probe.inject_synthetic_tiles(staged)

    def test_parse_handles_canonical_and_capture_prefixed_lines(self):
        sample = "\n".join([
            "P34|BOOT|console_coc",
            "P34|P4|EmptyText w=14.000000 h=31.000000 zoom=-999.000000",
            "P34|P4|FullText  w=14.000000 h=31.000000 zoom=-999.000000",
            "P34|P4|Zoom50    w=113.000000 h=31.000000 zoom=50.000000",
            "P34|P4|Zoom100   w=113.000000 h=31.000000 zoom=100.000000",
            "P34|P4|Zoom200   w=113.000000 h=31.000000 zoom=200.000000",
            "P34|DONE",
        ])
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "capture.txt"
            log.write_text(sample, encoding="utf-8")
            out = io.StringIO()
            with redirect_stdout(out):
                rc = probe.main(["parse", "--input", str(log)])
            self.assertEqual(rc, 0)
            self.assertEqual(
                out.getvalue().splitlines(),
                [
                    "P6856_EmptyText w=14.000000 h=31.000000 zoom=-999.000000",
                    "P6856_FullText w=14.000000 h=31.000000 zoom=-999.000000",
                    "P6856_Zoom50 w=113.000000 h=31.000000 zoom=50.000000",
                    "P6856_Zoom100 w=113.000000 h=31.000000 zoom=100.000000",
                    "P6856_Zoom200 w=113.000000 h=31.000000 zoom=200.000000",
                ],
            )

    def test_parse_errors_when_a_tile_is_missing(self):
        with self.assertRaises(ValueError):
            probe.parse_lines("P6856_EmptyText w=14.000000 h=31.000000 zoom=-999.000000\n")


if __name__ == "__main__":
    unittest.main()
