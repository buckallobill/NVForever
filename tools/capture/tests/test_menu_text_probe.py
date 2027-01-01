"""Synthetic tests for tools/capture/menu_text_probe.py; no game data or runs."""
import argparse
from pathlib import Path
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import menu_text_probe as probe  # noqa: E402

# Made-up files in the shape the probe looks for.
BOX = """<menu name="MessageMenu"><rect name="MM_MainRect">
<text name="MM_Title"><font>6</font><justify> &left; </justify></text>
<text name="Other"><justify>&right;</justify></text>
<text name="MM_MessageText"><font>2</font><justify> &left; </justify></text>
</rect></menu>"""
HUD = '<menu name="HUDMainMenu"><rect name="Dummy"/></menu>\n'


class MenuTextProbeTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        for rel, text in {"stock/Menus/message_menu.xml": BOX, "stock/Menus/Main/hud_main_menu.xml": HUD,
                          "uio/nvse/plugins/ui_organizer.dll": "dll", "uio/uio/settings.ini": "x", "mod/Menus/message_menu.xml": "mod"}.items():
            path = self.root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)

    def files(self, job):
        return probe.files(job, self.root / "stock", self.root / "uio", self.root / "mod")

    def test_the_bare_box_loses_only_its_two_texts_justify(self):
        xml = probe.bare_box(BOX)
        self.assertEqual(xml.count("<justify>"), 1)
        self.assertIn('<text name="Other"><justify>&right;</justify>', xml)
        self.assertIn('<text name="MM_MessageText"><brightness><mul>0.8</mul></brightness><font>2', xml)
        for bad in ("<menu/>", xml):
            with self.assertRaises(ValueError):
                probe.bare_box(bad)

    def test_each_job_holds_what_it_is_about(self):
        stock, bare, uio, mod = (self.files(j) for j in probe.JOBS)
        self.assertNotIn("menus/message_menu.xml", stock)
        self.assertEqual(stock["menus/main/hud_main_menu.xml"], bare["menus/main/hud_main_menu.xml"])
        self.assertIn("NVSE/Plugins/ui_organizer.dll", uio)
        self.assertNotIn("NVSE/Plugins/ui_organizer.dll", bare)
        self.assertIn(b"::HUDMainMenu::NVFP_Target50", uio["uio/public/nvfprobe.txt"])
        self.assertEqual(mod["menus/message_menu.xml"], b"mod")
        self.assertNotIn(b"lk_hud", mod["NVSE/user_defined_functions/lk_loop.gek"])
        self.assertNotIn(b"lk_set", mod["NVSE/user_defined_functions/lk_loop.gek"])

    def test_a_script_writes_the_zoom_of_two_texts_before_they_are_read(self):
        uio = self.files("uio")
        written = uio["NVSE/user_defined_functions/lk_set.gek"].decode()
        for name in ("NVFP_Set50", "NVFP_Over50"):
            self.assertIn(f'SetUIFloat "HUDMainMenu/{name}/zoom" 50', written)
            self.assertIn((name, "width"), probe.ZOOM_READS)
        loop = uio["NVSE/user_defined_functions/lk_loop.gek"]
        self.assertLess(loop.index(b"lk_set.gek"), loop.index(b"lk_zoom.gek"))

    def test_every_tile_read_is_in_the_files_and_every_script_called_is_written(self):
        uio = self.files("uio")
        xml = uio["menus/main/hud_main_menu.xml"].decode() + uio["menus/prefabs/nvfprobe/made.xml"].decode()
        for tile, _ in probe.HUD_READS + [r for r in probe.ZOOM_READS if r[0].startswith("NVFP_")]:
            self.assertIn(f'name="{tile}"', xml)
        loop = uio["NVSE/user_defined_functions/lk_loop.gek"].decode()
        for name in ("lk_hud", "lk_zoom", "lk_set", "lk_box", "lk_show0", "lk_show1", "lk_show2"):
            self.assertIn(f'"{name}.gek"', loop)
            self.assertIn(f"NVSE/user_defined_functions/{name}.gek", uio)
        for rel, text in uio.items():
            if rel.endswith(".gek"):
                words = [x.split()[0] for x in text.decode().splitlines() if x.split()]
                self.assertEqual(words.count("if"), words.count("endif"), rel)

    def test_the_copy_is_as_before_after_cleaning(self):
        game = self.root / "copy"
        (game / "Data/NVSE/Plugins/Scripts").mkdir(parents=True)
        (game / "Fallout_default.ini").write_text("old")
        other = game / "Data/NVSE/Plugins/Scripts/gr_other.txt"
        other.write_text("other")
        before = {p: p.read_bytes() for p in game.rglob("*") if p.is_file()}
        probe.put(game, {"Fallout_default.ini": b"new", "Data/menus/main/a.xml": b"a", other.relative_to(game).as_posix(): None})
        self.assertEqual((game / "Fallout_default.ini").read_text(), "new")
        # xNVSE runs whatever file lies in its script folders, a renamed one too.
        self.assertEqual([p.name for p in other.parent.iterdir()], [])
        probe.clean(game)
        self.assertEqual({p: p.read_bytes() for p in game.rglob("*") if p.is_file()}, before)
        self.assertFalse((game / "Data/menus").exists())

    def test_a_message_named_by_its_form_id_is_one_more_box(self):
        self.addCleanup(probe.BOXES.pop)
        probe.add_message("0004A9BC")
        files = self.files("stock")
        self.assertIn(b'"FalloutNV.esm" "4A9BC"', files["NVSE/user_defined_functions/lk_show3.gek"])
        self.assertIn(b"(b + 1) >= 4", files["NVSE/user_defined_functions/lk_loop.gek"])
        with self.assertRaises(argparse.ArgumentTypeError):
            probe.add_message("a name")

    def test_a_text_of_ones_own_is_one_more_box(self):
        self.addCleanup(probe.BOXES.pop)
        probe.add_text("One%rtwo")
        self.assertIn(b'MessageBoxEx "One%rtwo|Fine"', self.files("stock")["NVSE/user_defined_functions/lk_show3.gek"])
        for bad in ('a"b', "a|b", "a\nb"):
            with self.assertRaises(argparse.ArgumentTypeError):
                probe.add_text(bad)

    def test_no_script_negates_a_bracket(self):
        # xNVSE 6.4.8 refused `!(a || b)` (2026-12-30), and the whole script with it.
        for job in probe.JOBS:
            for rel, text in self.files(job).items():
                if rel.endswith(".gek"):
                    self.assertNotIn(b"!(", text, rel)

    def test_a_refused_script_is_named_from_this_starts_log_only(self):
        log = self.root / "nvse.log"
        self.assertEqual(probe.refused(log, 0), [])
        log.write_text("xNVSE: script file successfully precompiled at data/nvse/user_defined_functions/lk_box.gek\n"
                       "xNVSE: Failed to precompile script file at data/nvse/user_defined_functions/lk_loop.gek\n"
                       "xNVSE: Failed to precompile script file at data/nvse/user_defined_functions/other.gek\n")
        self.assertEqual(probe.refused(log, 0), ["lk_loop.gek"])
        self.assertEqual(probe.refused(log, log.stat().st_mtime + 1), [])

    def test_the_table_has_one_line_a_tile(self):
        log = "RUN|1.0|bare|6.48|57.3\nT|MM_Title|justify|-999.000\nT|MM_Title|x|60.000\nBOX|2.0|0|Hardcore question\nT|MM_Title|x|1.500\nDONE|3\n"
        self.assertEqual(probe.table(log).splitlines(), ["RUN bare 6.48 57.3", "  MM_Title: justify none x 60", "BOX 0 Hardcore question", "  MM_Title: x 1.5", "DONE"])


if __name__ == "__main__":
    unittest.main()
