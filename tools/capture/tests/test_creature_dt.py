"""tools/capture/creature_dt: the in-game scripts' shape, the reading of a log, the saved counts and the runner's files."""
import contextlib
import importlib.util
import io
import re
import tempfile
import unittest
from unittest import mock
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "creature_dt"


def load(name):
    # By file: casino_luck has modules of the same names, and the suite runs in one process.
    spec = importlib.util.spec_from_file_location(f"creature_dt_{name}", FOLDER / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


analyze, analyze_wear = load("analyze"), load("analyze_wear")
make_scripts, run_original = load("make_scripts"), load("run_original")


def scripts(kind, first="", cases=None):
    with tempfile.TemporaryDirectory() as d:
        make_scripts.main(d, kind, first, cases)
        return {p.name: p.read_text("ascii") for p in Path(d).rglob("*") if p.suffix in (".gek", ".txt")}


class Scripts(unittest.TestCase):
    def test_every_script_is_whole(self):
        for kind in make_scripts.JOBS:
            for first in ("", "moveto"):
                files = scripts(kind, first)
                for name, text in files.items():
                    where, depth = (kind, first, name), 0
                    for line in map(str.strip, text.splitlines()):
                        depth += line.startswith("if ") - (line == "endif")
                        self.assertGreaterEqual(depth, 0, where)
                        log = re.search(r'sv_Construct "([^"]*)"(.*)', line)
                        if log:
                            fields, values = re.findall(r"%[.\d]*[gfzin]", log[1]), re.findall(r"\([^)]*\)|\S+", log[2])
                            self.assertEqual(len(fields), len(values), (where, line))
                    self.assertEqual(depth, 0, where)
                    for wanted in re.findall(r'CompileScript "([^"]+)"', text):
                        self.assertIn(wanted, files, where)
                    self.assertLessEqual(set(re.findall(r'WriteStringToFile "([^"]+)"', text)), {"creaturedt.log"})

    def test_a_job_does_not_change_the_next(self):
        # `run_original.py COPY extra full` writes both in one process.
        first = scripts("full")
        scripts("extra", "moveto")
        self.assertEqual(scripts("full"), first)

    def test_no_case_follows_an_armed_trooper(self):
        self.assertEqual({k: [len(p) for p in make_scripts.parts(k)] for k in make_scripts.JOBS if len(make_scripts.parts(k)) > 1},
                         {"guns": [1, 1, 1, 1], "wear2": [1, 1, 7], "wear3": [8, 1]})
        for kind, cases in make_scripts.JOBS.items():
            parts = make_scripts.parts(kind)
            self.assertEqual([c for p in parts for c in p], cases)
            for part in parts:
                self.assertFalse(any(c[0].startswith("gun ") for c in part[:-1]), kind)

    def test_a_part_has_the_lines_of_its_cases(self):
        """What a case is given in the whole job it is given in its part, under a new number."""
        def settings(files, b):
            text = files["lk_case.gek"] + files["lk_put.gek"] + files["lk_start.gek"]
            found = re.findall(rf"^ *(?:else)?if b == {b}\n((?: {{3,}}(?!endif).*\n)+)", text, re.M)
            return [x.replace("  let armed := 1\n", "") for x in found if x.strip() != "let armed := 1"]
        for kind in ("guns", "wear2", "wear3"):
            whole, i = scripts(kind), 0
            for part in make_scripts.parts(kind):
                files = scripts(kind, cases=part)
                for b in range(len(part)):
                    self.assertGreater(len(settings(files, b)), 10)
                    self.assertEqual(settings(files, b), settings(whole, i), (kind, i))
                    i += 1
                armed = part[-1][0].startswith("gun ")
                self.assertEqual("AddItem rGun" in files["lk_put.gek"], armed)
                self.assertIn(f"if b >= {len(part)}\n", files["lk_loop.gek"])

    def test_dt_is_left_alone_where_armor_is_worn(self):
        # SetAV DamageThreshold cancels the armor's DT in the original.
        self.assertNotIn("SetAV DamageThreshold", "".join(scripts(k)[n] for k in ("wear", "wear2", "wear3") for n in ("lk_case.gek", "lk_step.gek")))
        # And any such SetAV earlier in the game does too, so armor is worn in jobs of its own.
        self.assertFalse([c[0] for k in ("full", "extra", "short", "guns") for c in make_scripts.JOBS[k] if c[8]])
        self.assertRegex(scripts("worn")["lk_case.gek"], r"if b == 4\s+Player.SetAV DamageThreshold 0\s+endif")


    def test_the_spore_carrier_must_be_near(self):
        for kind in ("full", "extra"):
            files, b = scripts(kind), [c[0] for c in make_scripts.JOBS[kind]].index("Spore Carrier")
            self.assertRegex(files["lk_put.gek"], rf"if b == {b}\s+rC.MoveTo Player 0 100 0\s+endif\s+end\s*$")
            self.assertRegex(files["lk_check.gek"], rf"if b == {b} && far > 190\s+let good := 0\s+endif")


class Reading(unittest.TestCase):
    def read(self, *lines):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d, "creaturedt.log")
            log.write_text("\n".join(lines), encoding="latin-1")
            with contextlib.redirect_stdout(io.StringIO()) as out:
                analyze.main([log])
        return out.getvalue()

    def test_the_rule_and_the_other_order(self):
        for d, dt, dr, dr_first, dt_first in ((60, 20, 30, 22, 28), (120, 20, 30, 64, 70), (60, 200, 30, 12, 12), (60, 20, 0, 40, 40)):
            self.assertAlmostEqual(analyze.rule(d, dt, dr), dr_first)
            self.assertAlmostEqual(analyze.dt_first(d, dt, dr), dt_first)

    def test_hits_and_pace(self):
        out = self.read("CASE|1|0|Rad|60|3|0|100|0|30|1",
                        "BLOW|10|0|0|90|1|2|100|30|1", "HIT|10.5|0|0|20|30|33", "MORE|0|33|0|0",
                        "BLOW|12|0|0|90|1|2|102.7|30|1", "HIT|12.5|0|0|20|30|96", "MORE|1|96|0|0",
                        "BLOW|13|0|0|250|1|2|104|30|1",
                        "BLOW|19|0|0|90|1|2|112|30|1", "HIT|19.5|0|0|20|30|33", "MORE|0|33|0|0", "HIT|19.6|0|0|20|30|0.5")
        self.assertIn("DT 20 DR 30: lost [33.0] on 2 | rule 33.00 (DT first 42.00", out)
        self.assertIn("DT 20 DR 30 critical: lost [96.0] on 1 | rule 96.00", out)
        # Every attack counts for the pace; the blow at 13 missed, so neither gap beside it is one between two hits.
        self.assertIn("game's clock, 3 gaps: average 4.00 s", out)
        self.assertIn("both hit, 1 gaps: average 2.70 s", out)
        self.assertIn("blows without a hit, at distance: [250]", out)
        self.assertIn("1 losses under 2 left out, 0.50", out)

    def test_worn_armor(self):
        out = self.read("CASE|1|0|Rad worn|60|2|1|100|25|0|1", "HIT|10|0|0|25|0|35", "MORE|0|35|640|100", "HIT|12|0|0|25|0|95", "MORE|1|95|631.95|100")
        self.assertIn("critical, DT read 25, DR 0, DT that fits 25.00, body 631.95, head 100.00, worn by 8.05 and 0.00", out)

    def test_cases_that_measured_nothing_say_so(self):
        case = "CASE|1|0|Rad worn|60|3|1|100|0|0|1"
        void = self.read(case, "HIT|10|0|0|0|0|90", "MORE|0|60|649.35|99.9", "HIT|12|0|0|0|0|180", "MORE|1|120|649.35|99.9")
        self.assertIn("NOT VALID: the armor worn gave no DT and did not wear", void)
        # NVForever reads DT 0 off worn armor that works.
        self.assertNotIn("NOT VALID", self.read(case, "HIT|10|0|0|0|0|52.5", "MORE|0|35|649.35|99.9", "HIT|12|0|0|0|0|52.5", "MORE|0|35|640.60|99.9"))
        bare = "CASE|1|0|Spore Carrier|50|2|0|100|0|0|1"
        self.assertIn("NOT VALID: no hit\n", self.read(bare, "QUIET|17|0", "END|17|0|0"))
        self.assertIn("NOT VALID: cut short", self.read(bare, "HIT|2|0|0|0|0|50", "MORE|0|50|0|0", "QUIET|17|0"))
        self.assertIn("NOT VALID: no hit at DT step 1", self.read(bare, "HIT|2|0|0|0|0|50", "MORE|0|50|0|0", "STEP|3|0|1|10|1", "STEP|4|0|2|20|1", "HIT|5|0|2|20|0|30", "MORE|0|30|0|0"))

    def test_an_empty_log_says_so(self):
        self.assertIn("NO HITS", self.read("RUN|1|creaturedt full|6.48|57.3"))


class Counts(unittest.TestCase):
    """The saved outputs say what README.md and combat-rules.md 10.2 say."""

    def test_which_order_each_run_shows(self):
        found = {}
        for path in sorted((FOLDER / "counts").glob("*.txt")):
            for line in path.read_text(encoding="utf-8").splitlines():
                m = re.match(r"  DT ([\d.]+)( DR \d+)?.*: lost \[([\d.]+)\] on \d+ \| rule ([\d.]+)(?: \(DT first ([\d.]+))?", line)
                if not m:
                    self.assertNotIn("| rule", line, path.name)
                    continue
                dt, dr, lost, rule, other = float(m[1]), m[2], float(m[3]), float(m[4]), m[5]
                if dr and dt == 20:
                    self.assertIn(lost, (rule, float(other)))
                    found.setdefault(path.stem, set()).add("DR" if lost == rule else "DT")
                else:
                    self.assertEqual(lost, rule, (path.name, line))
        self.assertEqual({k: v for k, v in found.items() if k.startswith("original")},
                         {"original-full": {"DR"}, "original-full-2": {"DR"}, "original-full-3": {"DR"}, "original-extra": {"DR"}, "original-extra-2": {"DR"}, "original-full-jip-defaults": {"DT"}, "original-short-jip-defaults": {"DT"}})
        self.assertEqual({k: v for k, v in found.items() if k.startswith("nvforever")},
                         {"nvforever-0.10.2-full": {"DT"}, "nvforever-5fff421f6-full": {"DT"}, "nvforever-a5c59519ec-full": {"DR"}})


    def test_todays_full_and_extra_ran_and_every_case_was_valid(self):
        for name, kind in (("original-full-3", "full"), ("original-extra-2", "extra")):
            text = (FOLDER / "counts" / f"{name}.txt").read_text(encoding="utf-8")
            self.assertEqual(re.findall(r"^(.*): damage", text, re.M), [c[0] for c in make_scripts.JOBS[kind]])
            self.assertNotIn("NOT VALID", text)

    def test_the_pace_table_of_the_notes(self):
        notes = (FOLDER.parents[2] / "docs/spec-notes/combat-rules.md").read_text(encoding="utf-8")
        runs = (("original-extra", "original-full-2", "original-full-3", "original-extra-2"), ("nvforever-0.10.2-full",), ("nvforever-5fff421f6-full",))
        for creature in ("Gecko", "Giant Radscorpion", "Deathclaw", "Spore Carrier", "Cazador", "Green Gecko"):
            row = re.search(rf"^\| {creature.capitalize()} \| (.*) \|$", notes[notes.index("one figure per run"):], re.M)[1].split(" | ")
            for told, names in zip(row, runs, strict=True):
                text = "\n".join((FOLDER / "counts" / f"{n}.txt").read_text(encoding="utf-8") for n in names)
                seen = re.findall(rf"^{creature}: .*\n  pace by the game's clock, (\d+) gaps: average ([\d.]+)", text, re.M)
                self.assertEqual(re.findall(r"([\d.]+) \((\d+)", told), [(mean, n) for n, mean in seen], creature)

    def test_each_creatures_damage_is_what_was_measured(self):
        """Every damage the jobs give a creature is the Health it took at DT 0, DR 0 in the original's last full run."""
        text = (FOLDER / "counts/original-full-3.txt").read_text(encoding="utf-8")
        seen = {n: float(d) for n, d in re.findall(r"^(.*): damage .*\n(?:  [^D].*\n)*  DT 0: lost \[([\d.]+)\]", text, re.M)}
        creatures = ("Giant Radscorpion", "Deathclaw", "Cazador", "Green Gecko", "Gecko", "Spore Carrier")
        for kind, cases in make_scripts.JOBS.items():
            for c in cases:
                if not c[0].startswith("gun "):
                    self.assertEqual(c[3], seen[next(n for n in creatures if c[0].startswith(n))], (kind, c[0]))

    def test_guns_in_parts_gave_what_the_whole_job_gave(self):
        def hits(name):
            out, gun = {}, ""
            for line in (FOLDER / "counts" / f"{name}.txt").read_text(encoding="utf-8").splitlines():
                gun = line.split()[1] if line.startswith("gun ") else gun
                m = re.match(r"  DR (\d+) DT (\d+) part (\d+)( critical)?: \[([\d.]+)", line)
                if m:
                    out.setdefault((gun, m[1], m[2], m[3] == "1", bool(m[4])), []).append(float(m[5]))
            return out
        one, two = hits("original-guns"), hits("original-guns-parts")
        self.assertEqual(sum(not k[3] and not k[4] for k in one.keys() & two.keys()), 8)
        for k in one.keys() & two.keys():
            self.assertAlmostEqual(max(one[k]), min(two[k]), delta=.02, msg=k)

    def test_worn_armor_in_the_original_fits_the_dt_it_reads(self):
        n = d = 0
        for name in ("original-worn", "original-wear"):
            for line in (FOLDER / "counts" / f"{name}.txt").read_text(encoding="utf-8").splitlines():
                m = re.match(r".*: damage (\d+),", line)
                d = float(m[1]) if m else d
                hit = re.match(r"  t \S+ lost ([\d.]+)( critical)?, DT read ([\d.]+), DR (\d+)", line)
                if hit:
                    n += 1
                    self.assertAlmostEqual(float(hit[1]), analyze.rule(d * (2 if hit[2] else 1), float(hit[3]), float(hit[4])), places=2, msg=line)
        self.assertEqual(n, 57)


class Wear(unittest.TestCase):
    def test_the_two_rules(self):
        # D, DT, DR as a share, plain, JIP's defaults: hits of combat-rules.md 10.2.
        for d, dt, r, plain, jip in ((60, 25, 0, 8.05, 8.75), (60, 50, 0, 0, 4.2), (125, 10, .7, 31.5, 7.175), (38.06, 18, 0, 4.357, 6.3), (16.06, 5, .4, 2.747, 1.5)):
            self.assertAlmostEqual(analyze_wear.plain(d, dt, r), plain, places=2)
            self.assertAlmostEqual(analyze_wear.jip(d, dt, r), jip, places=2)

    def test_a_log(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d, "x.log")
            log.write_text("CASE|1|0|Rad|60|2|1|100|25|0|1\nHIT|2|0|0|25|0|35\nMORE|0|35|641.30|99.9|0\nHIT|3|0|0|25|0|70\nMORE|0|70|641.30|91.85|1\n", encoding="latin-1")
            seen, _ = analyze_wear.read(log)
        self.assertEqual(list(seen.values()), [[(35, 8.05, 0)], [(70, 0, 8.05)]])

    def test_each_setup_follows_its_own_rule(self):
        """Every saved hit fits, but one line in each last run, which README.md explains."""
        for name, rule, total, odd in (("original-worn-wear-rule", "plain", 57, 0), ("original-wear2", "plain", 43, 0), ("original-wear3", "plain", 40, 1),
                                       ("original-wear2-jip-defaults", "jip defaults", 43, 0), ("original-wear3-jip-defaults", "jip defaults", 35, 1)):
            hits = none = 0
            for line in (FOLDER / "counts" / f"{name}.txt").read_text(encoding="utf-8").splitlines():
                m = re.search(r", (\d+) hits, .*\| fits (.*)", line)
                if m:
                    hits += int(m[1])
                    none += m[2] == "NONE"
                    self.assertTrue(m[2] == "NONE" or rule in m[2].split(", "), (name, line))
            self.assertEqual((hits, none), (total, odd), name)


    def test_the_health_of_the_wear_runs_fits_each_setups_order(self):
        for name in ("original-worn-wear-rule", "original-wear2", "original-wear3", "original-wear2-jip-defaults", "original-wear3-jip-defaults"):
            order = analyze.dt_first if name.endswith("defaults") else analyze.rule
            for line in (FOLDER / "counts" / f"{name}.txt").read_text(encoding="utf-8").splitlines():
                m = re.match(r"(.*): D ([\d.]+)(?: critical)?, DT ([\d.]+), DR ([\d.]+), part (\S+), .*Health \[(.*?)\]", line)
                if m:
                    head = 2 if m[5] == "1" and m[1].startswith("gun") else 1   # a creature's blow has no head bonus
                    want = order(float(m[2]), float(m[3]), float(m[4])) * head * (1.5 if "Hard" in m[1] else 1)
                    for got in m[6].split(", "):
                        self.assertAlmostEqual(float(got), want, delta=.02, msg=(name, line))


class Runner(unittest.TestCase):
    def test_it_writes_the_scripts_and_jips_settings(self):
        with tempfile.TemporaryDirectory() as d:
            game = Path(d)
            (game / "Fallout_default.ini").write_text("[General]\niFPSClamp=3\n", encoding="cp1252")
            old = game / "Data/NVSE/user_defined_functions/lk_old.gek"
            old.parent.mkdir(parents=True)
            old.write_text("", encoding="ascii")
            ini = game / "Data/NVSE/Plugins/jip_nvse.ini"
            run_original.prepare(game, "guns", False, '"Card 1"')
            self.assertIn("bSaveOnTravel=0", (game / "Fallout.ini").read_text("cp1252"))
            self.assertIn("iFPSClamp=0", (game / "Fallout.ini").read_text("cp1252"))
            self.assertEqual(run_original.device_in(game / "FalloutPrefs.ini"), '"Card 1"')
            self.assertIn("bIgnoreDTDRFix=0", ini.read_text("ascii"))
            self.assertIn("gun laser DR 30", (old.parent / "lk_start.gek").read_text("ascii"))
            self.assertFalse(old.exists())
            run_original.prepare(game, "short", True, '"Card 1"')
            self.assertFalse(ini.exists())
            self.assertIn("iFPSClamp=3", (game / "Fallout_default.ini.before-creature-dt").read_text("cp1252"))

    def test_where_the_graphics_card_comes_from(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.object(run_original, "documents", return_value=Path(d, "docs")):
            game, own = Path(d, "game"), Path(d, "docs/My Games/FalloutNV/FalloutPrefs.ini")
            game.mkdir()
            own.parent.mkdir(parents=True)
            with self.assertRaisesRegex(SystemExit, "sD3DDevice"):
                run_original.find_device(game)
            own.write_text('[Display]\nsD3DDevice="Own card"\n', encoding="cp1252")
            saved = own.read_bytes()
            self.assertEqual(run_original.find_device(game), '"Own card"')
            (game / "FalloutPrefs.ini").write_text('[Display]\nsD3DDevice=""\n', encoding="cp1252")
            self.assertEqual(run_original.find_device(game), '"Own card"')
            (game / "FalloutPrefs.ini").write_text('[Display]\nsD3DDevice="Copy card"\n', encoding="cp1252")
            self.assertEqual(run_original.find_device(game), '"Copy card"')
            self.assertEqual(run_original.find_device(game, "Given"), '"Given"')
            self.assertEqual(own.read_bytes(), saved)

    def launcher(self, parent):
        """The game (id 10) goes at once and a launcher (id 20) comes; another (id 5) was open before. What gets closed, and the message."""
        seen, killed = {"FalloutNV.exe": iter([{10}]), "FalloutNVLauncher.exe": iter([{5}, {5}])}, []
        later = {"FalloutNV.exe": set(), "FalloutNVLauncher.exe": {5, 20}}
        run = mock.Mock(side_effect=lambda cmd, **_: killed.append(cmd))
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()), \
                mock.patch.object(run_original, "processes", lambda name: next(seen[name], later[name])), \
                mock.patch.object(run_original, "parent", return_value=parent), mock.patch.object(run_original.time, "sleep"), \
                mock.patch.object(run_original.subprocess, "run", run), mock.patch.object(run_original.subprocess, "Popen"):
            with self.assertRaises(SystemExit) as stop:
                run_original.play(Path(d), "guns")
        return killed, str(stop.exception)

    def test_only_a_launcher_of_its_own_game_is_closed(self):
        killed, said = self.launcher(parent=10)
        self.assertEqual(killed, [["taskkill", "/F", "/PID", "20"]])
        self.assertIn("It was closed", said)
        killed, said = self.launcher(parent=4)
        self.assertEqual(killed, [])
        self.assertIn("close it yourself", said)

    def test_a_crash_is_started_again_a_broken_setup_is_not(self):
        def played(*logs):
            left = iter(logs)
            with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
                def start(game, job):
                    text = next(left)
                    (game / "creaturedt.log").write_text(text, encoding="latin-1")
                    return "DONE|" in text
                with mock.patch.object(run_original, "start", start):
                    try:
                        run_original.play(Path(d), "guns")
                        ended = "done"
                    except SystemExit:
                        ended = "stopped"
                return ended, len(list(Path(d).glob("creaturedt-guns-unfinished-*.log"))), len(list(left))
        crash = "CASE|1|0\nEND|2|0|8\nDID|3|1|placed"
        self.assertEqual(played(crash, "END|2|0|8\nDONE|9|1"), ("done", 1, 0))
        self.assertEqual(played(crash, crash, crash, crash), ("stopped", 3, 1))
        # A part has one case at times, so the setup is good once the player got to the runway.
        self.assertEqual(played("RUN|1\nDID|3|0|placed", "END|2|0|8\nDONE|9|1"), ("done", 1, 0))
        self.assertEqual(played("RUN|1", crash), ("stopped", 1, 1))

    def test_the_runner_counts_only_valid_cases(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d, "x.log")
            log.write_text("CASE|1|0|Rad|60|2|0|100|0|0|1\nHIT|2|0|0|0|0|60\nCASE|5|1|Spore Carrier|50|2|0|100|0|0|1\nQUIET|20|1\nFAIL|25|2\nDONE|26|3\n", encoding="latin-1")
            self.assertEqual(run_original.verdict(log), "1 cases valid, 1 left out by a failed check, 1 NOT VALID: Spore Carrier (no hit)")

    def test_a_job_with_troopers_is_played_in_parts(self):
        ran = []
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()), \
                mock.patch.object(run_original.run_repeat, "problems", return_value=[]), mock.patch.object(run_original, "processes", return_value=set()), \
                mock.patch.object(run_original, "find_device", return_value='"Card"'), \
                mock.patch.object(run_original, "play", lambda game, name: ran.append((name, re.findall(r'let sN := "(.*)"', (game / "Data/NVSE/user_defined_functions/lk_start.gek").read_text("ascii"))))):
            Path(d, "Fallout_default.ini").write_text("[General]\n", encoding="cp1252")
            Path(d, "Data/NVSE/Plugins").mkdir(parents=True)
            run_original.main([d, "guns", "short", "--jip-defaults"])
        self.assertEqual(ran, [*((f"guns-jip-defaults-{i + 1}", [c[0]]) for i, c in enumerate(make_scripts.GUNS)), ("short-jip-defaults", [c[0] for c in make_scripts.SHORT])])

    def test_its_jobs_exist(self):
        self.assertLessEqual(set(run_original.JOBS), set(make_scripts.JOBS))


if __name__ == "__main__":
    unittest.main()
