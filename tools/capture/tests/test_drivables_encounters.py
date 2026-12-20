"""Drivables metadata retains source signatures and native deferrals."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

CAPTURE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CAPTURE))
import script_functions as sf


class DrivablesMetadata(unittest.TestCase):
    def test_regenerated_metadata_matches_the_committed_catalogue(self):
        with tempfile.TemporaryDirectory() as directory:
            scan = sf.scan_masters(directory, sf.canonical_map([], {}))
        generated = {row["name"]: row for row in sf.build([], scan, {}, {})["functions"]}
        schema_dir = CAPTURE.parents[1] / "schemas" / "script"
        committed = {row["name"]: row for row in
                     json.loads((schema_dir / "functions.json").read_text(encoding="utf-8"))["functions"]}
        opcodes = json.loads((schema_dir / "command_opcodes.json").read_text(encoding="utf-8"))["opcodes"]
        self.assertEqual(len(sf.DRIVABLES_ENCOUNTERS), 5)
        for name, opcode, _, _, params in sf.DRIVABLES_ENCOUNTERS:
            with self.subTest(name=name):
                self.assertEqual(generated[name], committed[name])
                self.assertEqual(opcodes[name], opcode)
                self.assertEqual(committed[name].get("native_decode_deferred", False), bool(params))
