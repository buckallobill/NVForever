"""Static validation for the public ITR and Drivables probe catalogs.

All 66 documented command names and all 10 Drv:On* event names come from the public New
Vegas Drivables 1.0.2 author guide. See
https://into-the-rough.github.io/new-vegas-drivables/modders.html#commands and
https://into-the-rough.github.io/new-vegas-drivables/modders.html#events. The names
DrvReserved42F8 at 0x42F8 and DrvReserved4316 at 0x4316 were observed directly in the
runtime registration log (nvse.log) printed by xNVSE 6.4.9 when NewVegasDrivables 102
loaded in Fallout: New Vegas 1.4.0.525. They fill the two unused slots in the
0x42D8–0x4317 opcode range. The observation used black-box runtime execution only.
NewVegasDrivables.dll and plugin source code were not consulted.
"""

import json
import unittest
from pathlib import Path


CATALOGS = Path(__file__).resolve().parents[1] / "jip-probes"


class ProbeCatalogTests(unittest.TestCase):
    def test_catalogs_are_portable_capture_steps(self):
        for name in ("itr230", "drivables102"):
            with self.subTest(catalog=name):
                raw = (CATALOGS / f"{name}.steps.json").read_text(encoding="utf-8")
                doc = json.loads(raw)
                self.assertEqual(doc["format"], "fnv.capture.steps/1")
                self.assertEqual(doc["name"], name)
                self.assertNotRegex(raw, r"(?i)((?<![\w+.-])[a-z]:[\\/]|/users/|/home/|\\\\|\.fos\b|\bnvf-private\b)")
                seen = set()
                for step in doc["steps"]:
                    if "query" not in step:
                        self.assertIn(next(iter(step)), {"console", "frames"})
                        if "console" in step:
                            self.assertNotRegex(step["console"], r"(?i)^\s*(?:save|load)\b")
                        continue
                    key = (step["label"], step["field"])
                    self.assertNotIn(key, seen)
                    seen.add(key)
                    decls, marker, body = step["query"].partition("Begin Function { }\n")
                    self.assertTrue(marker, key)
                    self.assertTrue(decls, key)
                    for decl in decls.splitlines():
                        self.assertRegex(decl, r"^(?:ref|int|float|string_var|array_var) \w+$")
                    self.assertTrue(body.endswith("End\n"), key)
                opcodes, registrations = (9, 22) if name == "itr230" else (68, 10)
                self.assertEqual(sum(label.startswith(f"{name}.opcode.") for label, _ in seen), opcodes)
                self.assertEqual(sum(label.startswith(f"{name}.register.") for label, _ in seen), registrations)

    def test_drivables_opcode_queries_cover_both_blocks_in_order(self):
        blocks = (
            """DrvStartRide DrvStartRideTo DrvStartChase DrvStopRide DrvGetRideState
DrvGetRideDriver DrvGetRideTarget DrvSetRideSpeed DrvSetRideAggression DrvRepairVehicle
DrvRefuel DrvGetPlayerVehicle DrvGetVehicleHealth DrvGetFuel DrvSetFuel DrvSpawnVehicle
DrvMount DrvDismount DrvRecoverVehicle DrvDamageVehicle DrvPopTyre DrvSetVehicleLocked
DrvSetHorseTack DrvAddDriver DrvStartEncounter DrvGetEncounterAlive DrvSetVehicleFault
DrvHasVehicleFault DrvSetVehicleRestoration DrvRestoreVehicle DrvStartRace DrvEndRace
DrvReserved42F8 DrvHorseCrap IsDriving IsRiding DrvGetActorVehicle DrvGetVehicleDriver
IsPassenger IsInVehicle IsDrivable DrvGetVehicleType DrvGetPassengerCount DrvGetPassenger
DrvGetVehicleSpeed IsEngineRunning IsVehicleLocked IsVehicleOccupied IsVehicleWrecked
DrvGetVehicleCondition DrvGetFuelCapacity CanUseVehicle DrvGetVehicleUseFailure DrvGetActiveHorse
IsStabled DrvGetHorseCommand DrvSetHorseCommand DrvGetHorseBond DrvGetHorseTrait
DrvGetHorseStamina IsHorsePanicking DrvSetHorseName DrvReserved4316 DrvSetHorseBond""",
            "DrvSeatPlayer DrvRecordRoute DrvMarkRoute DrvContinueRide",
        )
        expected = (" ".join(blocks)).split()
        steps = json.loads((CATALOGS / "drivables102.steps.json").read_text(encoding="utf-8"))["steps"]
        opcodes = [step for step in steps if step.get("label", "").startswith("drivables102.opcode.")]
        self.assertEqual([step["label"].split(".")[-1] for step in opcodes], expected)
        for step, command in zip(opcodes, expected):
            self.assertIn(f'GetCommandOpcode "{command}"', step["query"])
            self.assertIn("SetFunctionValue", step["query"])

    def test_itr_steps_capture_controls_and_readbacks(self):
        steps = json.loads((CATALOGS / "itr230.steps.json").read_text(encoding="utf-8"))["steps"]
        queries = {(step["label"], step["field"]): step["query"] for step in steps if "query" in step}
        for label, command in {
            "dialogue.callerless": "let sLine := GetCurrentDialogue\n",
            "dialogue.null": "rNull.GetCurrentDialogue",
            "dialogue.settler.hello": "rNPC.Say HELLO\nSetFunctionValue (rNPC.GetCurrentDialogue)",
            "perks.rejected.missing": "let aRows := GetEligiblePerksEx\n",
            "perks.rejected.actor": "GetEligiblePerksEx PlayerREF",
            "perks.player.0": "PlayerREF.GetEligiblePerksEx 0",
            "limb.intact.velocity": "rT.SetDismemberedLimbVelocity 0",
            "limb.kill": "rT.KillActor rP 1 1",
            "limb.gone.velocity": "rT.SetDismemberedLimbVelocity 1 50.0 0.0 100.0",
            "limb.gone.velocity_intact_control": "rT.SetDismemberedLimbVelocity 0 50.0 0.0 100.0",
        }.items():
            self.assertIn(command, queries[f"itr230.{label}", "value"])
        for receiver in ("rP", "rT"):
            label = f"itr230.dialogue.{receiver}"
            self.assertIn(f"TypeOf ({receiver}.GetCurrentDialogue)", queries[label, "type"])
            self.assertIn(f"SetFunctionValue ({receiver}.GetCurrentDialogue)", queries[label, "value"])
            self.assertIn(f"SetFunctionValue ({receiver}.GetActorCoverInfo)",
                          queries[f"itr230.cover.{receiver}.GetActorCoverInfo", "value"])
            for limb in (0, 1, 2, -1, 99):
                self.assertIn(f"SetFunctionValue ({receiver}.GetLimbGoneType {limb})",
                              queries[f"itr230.limb.{receiver}.{limb}", "value"])
            for field in ("hasCover", "hasProcedure", "state", "navmesh", "triangle"):
                cover = queries[f"itr230.cover.{receiver}.GetActorCoverInfo", field]
                self.assertIn(f'let aCover := {receiver}.GetActorCoverInfo\nSetFunctionValue (aCover["{field}"])', cover)
        positions = {(step["label"], step["field"]): i for i, step in enumerate(steps) if "query" in step}
        settler = "itr230.dialogue.settler.hello"
        immediate = queries[settler, "value"]
        delayed = queries[settler, "after_five_frames"]
        self.assertIn('GetFormFromMod "FalloutNV.esm" "104F06"\n', immediate)
        self.assertEqual(delayed, immediate.replace("rNPC.Say HELLO\n", ""))
        self.assertEqual(steps[positions[settler, "value"] + 1], {"frames": 5})
        self.assertEqual(positions[settler, "after_five_frames"], positions[settler, "value"] + 2)

        start = positions["itr230.perks.level1", "level"]
        self.assertIn("PlayerREF.GetLevel", steps[start]["query"])
        self.assertEqual(positions["itr230.perks.level1", "value"], start + 1)
        self.assertIn("let aRows := GetEligiblePerksEx 256\n", steps[start + 1]["query"])
        level_up = steps.index({"console": "player.setlevel 2"})
        for field in ("perk", "name", "status", "eligible", "ownedRank",
                      "nextRank", "maxRank", "blockers", "indeterminate"):
            i = positions["itr230.perks.level1", field]
            self.assertLess(start + 1, i)
            self.assertLess(i, level_up)
            self.assertIn("let aRows := GetEligiblePerksEx 256\n", steps[i]["query"])
        for field in ("argForm", "argValue", "comparison", "currentValue", "function",
                      "kind", "missingValue", "requiredValue", "text"):
            i = positions["itr230.perks.blocker", field]
            self.assertLess(start + 1, i)
            self.assertLess(i, level_up)
            self.assertIn("let aRows := GetEligiblePerksEx 256\n", steps[i]["query"])
        self.assertEqual(steps[level_up + 1], {"frames": 2})
        self.assertEqual(positions["itr230.perks.level2", "level"], level_up + 2)
        self.assertIn("PlayerREF.GetLevel", steps[level_up + 2]["query"])
        controls = (
            ("256", "GetEligiblePerksEx 256"),
            ("256.1", "GetEligiblePerksEx 256 1"),
            ("256.2", "GetEligiblePerksEx 256 2"),
            ("level2", "GetEligiblePerksEx 0"),
            ("player.0", "PlayerREF.GetEligiblePerksEx 0"),
            ("rT.0", "rT.GetEligiblePerksEx 0"),
            ("rT.256", "rT.GetEligiblePerksEx 256"),
        )
        for i, (label, command) in enumerate(controls, level_up + 3):
            self.assertEqual(positions[f"itr230.perks.{label}", "value"], i)
            self.assertIn(f"let aRows := {command}\nSetFunctionValue (ar_Size aRows)", steps[i]["query"])
        add_perk = level_up + 3 + len(controls)
        self.assertEqual(steps[add_perk], {"console": "player.AddPerk 0010F09E"})
        for i, flag in enumerate((0, 8, 256), add_perk + 1):
            self.assertEqual(positions[f"itr230.perks.owned.{flag}", "value"], i)
            self.assertIn(f"let aRows := GetEligiblePerksEx {flag}\n", steps[i]["query"])
        self.assertEqual(steps[add_perk + 4], {"console": "player.RemovePerk 0010F09E"})
        kill = next(i for i, step in enumerate(steps) if step.get("label") == "itr230.limb.kill")
        self.assertEqual(steps[kill + 1], {"frames": 5})
        self.assertEqual([step["label"] for step in steps[kill + 7:kill + 9]],
                         ["itr230.limb.gone.velocity", "itr230.limb.gone.velocity_intact_control"])
        for step, slot in zip(steps[kill + 2:kill + 7], (0, 1, 2, 3, 4), strict=True):
            self.assertIn(f"rT.GetLimbGoneType {slot}", step["query"])
        equip = steps.index({"console": "player.equipitem 15169"})
        dispel = steps.index({"console": "player.dispelallspells"})
        self.assertEqual(steps[equip + 1], {"frames": 5})
        self.assertLess(equip + 2, dispel)
        for step, field in ((steps[equip + 2], "count_before_dispel"),
                            (steps[dispel + 2], "count_after_dispel")):
            self.assertEqual((step["label"], step["field"]), ("itr230.effect.OnEffectRemoved", field))
            self.assertIn('AuxVarSize "*nvf230OnEffectRemovedIndex"', step["query"])
