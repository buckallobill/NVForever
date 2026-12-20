"""The quest pilot's batch runner (tools/smoke/pilot/batch.py): chain picking and the summary."""

import argparse
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parents[1] / "pilot"
sys.path.insert(0, str(HERE))

import batch  # noqa: E402


class Picking(unittest.TestCase):
    def test_every_chain_by_default_and_named_ones(self):
        every = batch.chains([])
        self.assertTrue(len(every) > 100, "the walkthrough folder holds the chains")
        picked = batch.chains(["intro", "ghost-town-gunfight.actions.json"])
        self.assertEqual([batch.name_of(c) for c in picked], ["ghost-town-gunfight", "intro"])

    def test_main_chains_run_before_their_variants(self):
        picked = batch.chains(["bye-bye-love", "bye-bye-love-dawn", "beggar", "ant-misbehavin"])
        order = [batch.name_of(c) for c in batch.in_order(picked)]
        self.assertEqual(order, ["ant-misbehavin", "beggar", "bye-bye-love", "bye-bye-love-dawn"])

    def test_an_unknown_chain_is_refused(self):
        with self.assertRaises(SystemExit):
            batch.chains(["no-such-chain"])


class StartSave(unittest.TestCase):
    def test_a_missing_start_save_stops_the_batch(self):
        import contextlib, io, tempfile
        with tempfile.TemporaryDirectory() as home, contextlib.redirect_stderr(io.StringIO()) as err:
            code = batch.main(["--exe", "x", "--data", "x", "--fnvtool", "x", "--home", home, "--only", "intro", "--out", home])
        self.assertEqual(code, 2, "no game is started from a new game in its place")
        self.assertIn("no start save", err.getvalue())


class ProcessReuse(unittest.TestCase):
    def test_chunks_share_a_save_and_leave_new_games_on_the_cold_path(self):
        with tempfile.TemporaryDirectory() as raw:
            home = Path(raw)
            saves = home / "saves"
            saves.mkdir()
            common = saves / "common.nvfsave"
            common.touch()
            (saves / "other.nvfsave").touch()
            chains = []
            for index, save in enumerate([None, None, None, "other", "intro", None]):
                chain = home / f"{index}.actions.json"
                chain.write_text(json.dumps({"save": save}), encoding="utf-8")
                chains.append(chain)
            groups = batch.reuse_chunks(chains, argparse.Namespace(home=raw, start="common", chunk_size=2))
            self.assertEqual(groups, [(common, chains[:2]), (common, chains[2:3]),
                                      (saves / "other.nvfsave", chains[3:4]), (None, chains[4:5]),
                                      (common, chains[5:])])

    def test_report_cleanup_refuses_a_link_to_chain_input(self):
        with tempfile.TemporaryDirectory() as raw:
            home = Path(raw)
            start = home / "common.nvfsave"
            start.write_bytes(b"immutable start")
            chain = home / "first.actions.json"
            chain.write_text("{}", encoding="utf-8")
            out = home / "out"
            report = out / "reports" / "first.report.json"
            report.parent.mkdir(parents=True)
            report.hardlink_to(chain)
            args = argparse.Namespace(out=str(out), home=raw, exe="game", data="Data", fnvtool="trace",
                                      low_load=False, window_at="", save_load=False, minutes=4)
            with patch.object(batch, "headless_trace", return_value=None), \
                    patch.object(batch, "run_worker") as worker:
                results = batch.run_chunk(start, [chain], args, 0)
            worker.assert_not_called()
            self.assertIn("report would overwrite another batch file", results[0]["error"])
            self.assertEqual(chain.read_text(encoding="utf-8"), "{}")
            self.assertTrue(report.samefile(chain))

    def test_crash_preserves_completed_report_and_resumes_at_the_following_chain(self):
        self.check_restart("raise SystemExit(7)", "exited with code 7")

    def test_timeout_kills_worker_and_resumes_at_the_following_chain(self):
        self.check_restart("time.sleep(60)", "timed out")

    def test_partial_report_accounts_for_the_worker_exit(self):
        self.check_restart(
            'Path(entry["out"]).write_text(json.dumps({"format":"fnv.pilot.report/1",'
            '"findings":[{"kind":"run_ended"}]})); raise SystemExit(0)',
            "ended on this chain (run_ended)",
        )

    def check_restart(self, failure, message):
        fake_game = """
import json, sys, time
from pathlib import Path
for entry in json.loads(Path(sys.argv[1]).read_text())["chains"]:
    if entry["name"] == "broken":
        FAILURE
    path = Path(entry["out"])
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps({"format": "fnv.pilot.report/1", "steps": []}))
    temporary.replace(path)
""".replace("FAILURE", failure)
        with tempfile.TemporaryDirectory() as raw:
            home = Path(raw)
            start = home / "common.nvfsave"
            start.write_bytes(b"immutable start")
            names = ("clean", "broken", "remaining")
            chains = [home / f"{name}.actions.json" for name in names]
            for chain in chains:
                chain.write_text("{}", encoding="utf-8")
            args = argparse.Namespace(out=str(home / "out"), home=raw, exe="game", data="Data", fnvtool="trace",
                                      low_load=False, window_at="", save_load=False, minutes=4, speed=4.0,
                                      fast_voice=True, low_render=True)
            spawn = subprocess.Popen
            run = batch.run_worker
            manifests = []

            def launch(cmd, **options):
                manifest = Path(cmd[-1])
                contents = json.loads(manifest.read_text(encoding="utf-8"))
                manifests.append([entry["name"] for entry in contents["chains"]])
                staged = Path(contents["start_save"])
                self.assertEqual(staged.read_bytes(), start.read_bytes())
                self.assertNotIn("saves", staged.relative_to(home).parts)
                self.assertEqual(cmd[cmd.index("--pilot-speed") + 1], "4.0")
                return spawn([sys.executable, "-c", fake_game, str(manifest)], **options)

            def short_budget(cmd, jobs, _budget, log, **options):
                return run(cmd, jobs, 1, log, **options)

            with patch.object(batch, "headless_trace", return_value=None), \
                    patch.object(batch.subprocess, "Popen", side_effect=launch), \
                    patch.object(batch, "run_worker", side_effect=short_budget):
                results = batch.run_chunk(start, chains, args, 0)
            self.assertEqual(manifests, [list(names), ["remaining"]])
            self.assertEqual([row["chain"] for row in results], list(names))
            self.assertIn("report", results[0])
            self.assertIn(message, results[1]["error"])
            self.assertIn("report", results[2])
            self.assertEqual(start.read_bytes(), b"immutable start")


class LoadOrder(unittest.TestCase):
    def test_formids_move_to_the_run_s_load_order(self):
        # A Dead Money chain's 0x01 is DeadMoney.esm; on a load order with it at 0x03 it moves.
        index = [0, 3]
        self.assertEqual(batch.remap_ids("0x0100D0A1", index), "0x0300D0A1")
        self.assertEqual(batch.remap_ids("scripted:0x0100C7F3 and 0100ABCD", index), "scripted:0x0300C7F3 and 0300ABCD")
        # The base game's (top byte 0), a name or a longer word are left alone.
        self.assertEqual(batch.remap_ids("0x0010A18E VMS18 0x0100D0A1FF", index), "0x0010A18E VMS18 0x0100D0A1FF")
        self.assertEqual(batch.remap_ids({"a": ["0x01000001"], "b": 3}, index), {"a": ["0x03000001"], "b": 3})

    def test_a_plugin_missing_from_the_order_keeps_its_ids(self):
        self.assertEqual(batch.remap_ids("0x01000001", [0, None]), "0x01000001")


class PilotOptions(unittest.TestCase):
    def test_default_window_and_no_ini(self):
        with tempfile.TemporaryDirectory() as raw:
            home = Path(raw)
            self.assertEqual(batch.pilot_options(argparse.Namespace(), home), ["--size", "640x360"])
            self.assertFalse((home / "NVForever.ini").exists())

    def test_low_load_and_explicit_size(self):
        with tempfile.TemporaryDirectory() as raw:
            home = Path(raw)
            flags = batch.pilot_options(argparse.Namespace(low_load=True), home)
            self.assertEqual(flags, ["--size", "320x180", "--graphics", "vanilla", "--no-sun-shadows", "--no-grass", "--no-lod"])
            args = argparse.Namespace(size="", low_load=True, fast_voice=True, low_render=True, speed=3.5)
            self.assertEqual(batch.pilot_options(args, home), flags[2:] + ["--pilot-fast-voice", "--pilot-low-render", "--pilot-speed", "3.5"])
            ini = (home / "NVForever.ini").read_text(encoding="utf-8")
            self.assertIn("anti-aliasing=Off\n", ini)
            self.assertIn("display-sync=off\n", ini)

    def test_low_load_child_priority(self):
        cmd = ["tool", "argument"]
        fallback = patch.object(batch.subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0x4000, create=True)
        with fallback, patch.object(batch.os, "name", "nt"):
            self.assertEqual(batch.launch_command(cmd, True), (cmd, {"creationflags": 0x4000}))
        with patch.object(batch.os, "name", "posix"):
            self.assertEqual(batch.launch_command(cmd, True), (["nice", "-n", "10", *cmd], {}))
            self.assertEqual(batch.launch_command(cmd, False), (cmd, {}))

    def test_combo_passes_flags_to_the_game_and_both_children_get_priority(self):
        with tempfile.TemporaryDirectory() as raw, patch.object(batch.subprocess, "run") as run:
            home = Path(raw).resolve()
            trace_exe = home / "trace"
            trace_exe.touch()
            run.return_value.returncode = 0
            code = batch.main([
                "--exe", "game", "--fnvtool", str(trace_exe), "--data", "data", "--home", str(home),
                "--start=", "--only", "intro", "--out", str(home / "out"), "--fast",
            ])
            self.assertEqual(code, 0)
            self.assertEqual(run.call_count, 2)
            trace, game = run.call_args_list
            game_cmd = game.args[0]
            self.assertIn("--pilot-fast-voice", game_cmd)
            self.assertIn("--pilot-low-render", game_cmd)
            self.assertEqual(game_cmd[game_cmd.index("--pilot-speed") + 1], "2.0")
            job_home = Path(game.kwargs["env"]["NVFOREVER_HOME"])
            self.assertTrue((job_home / "NVForever.ini").is_file())
            self.assertFalse((home / "NVForever.ini").exists())
            if sys.platform == "win32":
                self.assertEqual(trace.kwargs["creationflags"], game.kwargs["creationflags"])
                self.assertEqual(game.kwargs["creationflags"], 0x4000)
            else:
                self.assertEqual(trace.args[0][:3], game_cmd[:3])
                self.assertEqual(game_cmd[:3], ["nice", "-n", "10"])

    def test_invalid_speed_values(self):
        for text, speed in (("2.5", 2.5), ("6", 6.0), ("8", 8.0), ("12", 12.0)):
            self.assertEqual(batch.pilot_speed(text), speed)
        for text in ("NaN", "Infinity", "0", "12.01", "bad"):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                batch.pilot_speed(text)


class Summary(unittest.TestCase):
    def test_a_soft_lock_ranks_above_the_pilots_own_trouble(self):
        quiet = {"chain": "a", "report": {"steps": [{"step": 0}], "findings": [{"kind": "fight_not_won", "step": 0}], "divergences": [], "softlocks": 0, "headless": {}}}
        locked = {"chain": "b", "report": {"steps": [{"step": 0}], "findings": [], "divergences": [], "softlocks": 1, "headless": {}}}
        rows = batch.summarise([quiet, locked])
        self.assertEqual([r["chain"] for r in rows], ["b", "a"])
        self.assertEqual(rows[1]["findings"], {"fight_not_won": 1})

    def test_a_run_without_report_is_worst_and_said_so(self):
        crashed = {"chain": "c", "error": "no report"}
        fine = {"chain": "d", "report": {"steps": [], "findings": [], "divergences": [], "softlocks": 0}}
        rows = batch.summarise([fine, crashed])
        self.assertEqual(rows[0]["chain"], "c")
        text = batch.markdown(rows)
        self.assertIn("| c |", text)
        self.assertIn("**c**: no report", text)

    def test_quest_stoppers_are_quoted(self):
        r = {"chain": "e", "report": {"steps": [{"step": 3, "error": "x"}], "divergences": [], "softlocks": 0, "findings": [
            {"kind": "unreachable", "step": 3, "text": "door 00083919 is locked"},
            {"kind": "stuck", "step": 4, "text": "the last 10 units"},
        ]}}
        row = batch.summarise([r])[0]
        self.assertEqual(row["failed"], 1)
        self.assertEqual(len(row["first"]), 1)
        self.assertIn("door 00083919", row["first"][0])


if __name__ == "__main__":
    unittest.main()
