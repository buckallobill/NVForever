"""The code-mod source template publishes what the catalog schema, and so the game, takes."""
import importlib.util
import json
from pathlib import Path
import re
import sys
import unittest

ROOT = Path(__file__).resolve().parents[3]
SCRIPTS_DIR = ROOT / "templates/codemods-repo/scripts"
GENERATOR = SCRIPTS_DIR / "generate_index.py"
GENERATOR_TESTS = SCRIPTS_DIR / "test_generate_index.py"
LAUNCHER_CODEMODS = ROOT / "crates/nvf-launcher/src/codemods.rs"
SCHEMA = ROOT / "schemas/codemod/codemods-index.schema.json"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
spec = importlib.util.spec_from_file_location("generate_index", GENERATOR)
generator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(generator)
# Expose GeneratorTests so CI executing tools/codemods/tests also runs every template generator test.
from test_generate_index import GeneratorTests  # noqa: E402, F401


class SourceTemplate(unittest.TestCase):
    def test_lists_match_the_schema(self):
        schema = json.loads(SCHEMA.read_text(encoding="utf-8"))
        fields = schema["$defs"]["release"]["properties"]
        self.assertEqual(list(generator.APIS), fields["api"]["enum"])
        self.assertEqual(generator.PERMISSIONS, set(fields["permissions"]["items"]["enum"]))

    def test_the_schema_ties_runtime_to_the_kind(self):
        release = json.loads(SCHEMA.read_text(encoding="utf-8"))["$defs"]["release"]
        rules = {rule["if"]["required"][0]: rule["then"] for rule in release["allOf"] if "if" in rule}
        self.assertIn("runtime", rules["scripts"]["required"])
        self.assertEqual(rules["scripts"]["properties"]["runtime"]["enum"], ["luau", "script-host"])
        self.assertEqual(rules["scripts"]["properties"]["api"]["enum"], list(generator.SCRIPT_APIS))
        self.assertEqual(rules["component"]["properties"]["runtime"]["enum"], ["wasm"])

    def test_the_schema_and_template_take_the_same_script_names(self):
        fields = json.loads(SCHEMA.read_text(encoding="utf-8"))["$defs"]["release"]["properties"]
        pattern = re.compile(fields["scripts"]["items"]["pattern"])
        for name in (".lua", "lib/.luau", "a.lua", "lib/A.LUAU", "..lua", ".hidden.lua", "a.txt"):
            with self.subTest(name=name):
                self.assertEqual(bool(pattern.search(name)), generator.safe_script_path(name))

    def test_tags_and_aliases_match_the_launcher(self):
        source = LAUNCHER_CODEMODS.read_text(encoding="utf-8")
        match = re.search(r"const TAG_ALIASES:[^=]*=\s*&\[(.*?)\];", source, re.DOTALL)
        self.assertIsNotNone(match, "TAG_ALIASES not found in crates/nvf-launcher/src/codemods.rs")
        block = match.group(1)
        parsed = []
        for canonical, aliases_raw in re.findall(r'Tag::\w+,\s*"([^"]+)",\s*&\[([^\]]*)\]', block):
            aliases = tuple(re.findall(r'"([^"]+)"', aliases_raw))
            parsed.append((canonical, aliases))
        self.assertEqual(len(parsed), 11)
        self.assertEqual(tuple(parsed), generator.TAG_ALIASES)


if __name__ == "__main__":
    unittest.main()
