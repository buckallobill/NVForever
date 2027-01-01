"""Tests for tools/release/check_workflows.py (#1999): the repository's own workflows pass,
and each rule catches what it is for."""

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools" / "release"))

import check_workflows as cw  # noqa: E402

SHA = "d1527c8f67ef9af357290475d4af4b0fab8f12e0"

GOOD = f"""name: release
permissions:
  contents: read
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: Swatinem/rust-cache@{SHA} # v2
        with:
          workspaces: x
  publish:
    needs: build
    permissions:
      contents: write
    steps:
      - name: Release
        uses: softprops/action-gh-release@{SHA} # v3
"""


class CheckWorkflows(unittest.TestCase):
    def test_the_repositorys_workflows_pass(self):
        files = sorted((ROOT / ".github" / "workflows").glob("*.yml"))
        self.assertTrue(files)
        for f in files:
            self.assertEqual(cw.problems_in(f.name, f.read_text(encoding="utf-8")), [], f.name)
        self.assertEqual(cw.main(ROOT), 0)

    def test_the_workflows_build_with_the_pinned_toolchain(self):
        pinned = cw.pinned_toolchain(ROOT)
        self.assertIsNotNone(pinned)
        self.assertNotEqual(pinned, "stable")
        seen = 0
        for f in sorted((ROOT / ".github" / "workflows").glob("*.yml")):
            text = f.read_text(encoding="utf-8")
            seen += sum(1 for line in text.splitlines() if cw.TOOLCHAIN.match(line))
            self.assertEqual(cw.toolchain_problems(f.name, text, pinned), [], f.name)
        self.assertGreater(seen, 0)

    def test_a_floating_or_other_toolchain_is_refused(self):
        step = "      - uses: dtolnay/rust-toolchain@{} # stable\n        with:\n          toolchain: {}\n"
        self.assertEqual(cw.toolchain_problems("ci.yml", step.format(SHA, '"1.2.3"'), "1.2.3"), [])
        self.assertEqual(cw.toolchain_problems("ci.yml", step.format(SHA, "1.2.3 # pinned"), "1.2.3"), [])
        p = cw.toolchain_problems("ci.yml", step.format(SHA, "stable"), "1.2.3")
        self.assertEqual(p, ["ci.yml:3: toolchain 'stable', not '1.2.3' as rust-toolchain.toml names"])
        p = cw.toolchain_problems("ci.yml", step.format(SHA, "'1.2.4'"), "1.2.3")
        self.assertEqual(len(p), 1, p)
        p = cw.toolchain_problems("ci.yml", step.format(SHA, "stable"), None)
        self.assertTrue(p and "names no channel" in p[0], p)

    def test_the_wasm_job_keeps_its_own_toolchain_and_overrides_the_file(self):
        own = cw.OTHER_TOOLCHAINS[("ci.yml", "codemod-wasm")]
        job = "jobs:\n  {}:\n    steps:\n      - with:\n          toolchain: \"{}\"\n"
        env = "      - env:\n          RUSTUP_TOOLCHAIN: \"{}\"\n"
        good = job.format("codemod-wasm", own) + env.format(own)
        self.assertEqual(cw.toolchain_problems("ci.yml", good, "1.2.3"), [])
        # Without the override rustup would follow rust-toolchain.toml.
        p = cw.toolchain_problems("ci.yml", job.format("codemod-wasm", own), "1.2.3")
        self.assertTrue(len(p) == 1 and "does not set RUSTUP_TOOLCHAIN" in p[0], p)
        # Only its own version, in both places, and only in that job of that workflow.
        self.assertEqual(len(cw.toolchain_problems("ci.yml", job.format("codemod-wasm", "1.2.3") + env.format("1.2.3"), "1.2.3")), 3)
        self.assertEqual(len(cw.toolchain_problems("ci.yml", good + job.format("core", own)[6:], "1.2.3")), 1)
        self.assertEqual(len(cw.toolchain_problems("build.yml", good, "1.2.3")), 2)

    def test_the_pinned_toolchain_is_read_from_the_file(self):
        import tempfile

        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            self.assertIsNone(cw.pinned_toolchain(root))
            (root / "rust-toolchain.toml").write_text('# c\n[toolchain]\nchannel = "1.2.3"\n', encoding="utf-8")
            self.assertEqual(cw.pinned_toolchain(root), "1.2.3")

    def test_the_repositorys_own_jobs_run_before_and_after_its_move(self):
        # A job limited to one owner's name would stop, silently, when the repository moves to
        # its organisation (#9647).
        owners = "contains(fromJSON('[\"LootJunkieAzza/NVForever\", \"Forever-Engine/NVForever\"]'), github.repository)"
        for name in ("main-red", "mirror-gitlab", "nightly", "profiler", "release-tests", "release-tests-red"):
            text = (ROOT / ".github" / "workflows" / f"{name}.yml").read_text(encoding="utf-8")
            self.assertIn(owners, text, name)
        for f in (ROOT / ".github" / "workflows").glob("*.yml"):
            self.assertNotRegex(f.read_text(encoding="utf-8"), r"github\.repository(_owner)? *[!=]=", f.name)

    def test_the_guard_answers_a_merge_queue(self):
        text = (ROOT / ".github" / "workflows" / "game-data-guard.yml").read_text(encoding="utf-8")
        self.assertRegex(text, r"(?m)^  merge_group:$")

    def test_a_good_release_workflow_passes(self):
        self.assertEqual(cw.problems_in("release.yml", GOOD), [])

    def test_write_at_the_top_is_refused(self):
        text = GOOD.replace("permissions:\n  contents: read\njobs:", "permissions:\n  contents: write\njobs:")
        p = cw.problems_in("release.yml", text)
        self.assertTrue(any("the workflow's permissions write contents" in x for x in p), p)
        self.assertTrue(any("do not give contents: read" in x for x in p), p)
        p = cw.problems_in("release.yml", GOOD.replace("permissions:\n  contents: read\n", "permissions: write-all\n", 1))
        self.assertTrue(any("write *" in x for x in p), p)

    def test_no_workflow_permissions_is_refused(self):
        p = cw.problems_in("release.yml", GOOD.replace("permissions:\n  contents: read\n", "", 1))
        self.assertEqual(p, ["release.yml: no workflow-level permissions (the token would get the repository's default)"])

    def test_write_in_another_job_or_workflow_is_refused(self):
        # The build job, or the publish job of a workflow not listed.
        text = GOOD.replace("    runs-on: ubuntu-latest\n    steps:", "    runs-on: ubuntu-latest\n    permissions:\n      contents: write\n    steps:", 1)
        self.assertEqual(cw.problems_in("release.yml", text), ["release.yml: job build writes contents, and is not listed in WRITERS"])
        self.assertEqual(cw.problems_in("ci.yml", GOOD), ["ci.yml: job publish writes contents, and is not listed in WRITERS"])

    def test_another_write_only_where_the_job_and_permission_are_listed(self):
        # main-red.yml's and release-tests-red.yml's alarms may write issues; no other job, file or permission.
        text = GOOD.replace("      contents: write\n", "      issues: write\n").replace("  publish:", "  alarm:")
        self.assertEqual(cw.problems_in("main-red.yml", text), [])
        self.assertEqual(cw.problems_in("release-tests-red.yml", text), [])
        self.assertEqual(cw.problems_in("ci.yml", text), ["ci.yml: job alarm writes issues, and is not listed in WRITERS"])
        other = text.replace("issues: write", "pull-requests: write")
        self.assertEqual(cw.problems_in("main-red.yml", other), ["main-red.yml: job alarm writes pull-requests, and is not listed in WRITERS"])
        self.assertEqual(cw.problems_in("release-tests-red.yml", other), ["release-tests-red.yml: job alarm writes pull-requests, and is not listed in WRITERS"])

    def test_third_party_actions_need_a_sha_and_a_comment(self):
        p = cw.problems_in("release.yml", GOOD.replace(f"Swatinem/rust-cache@{SHA} # v2", "Swatinem/rust-cache@v2"))
        self.assertEqual(len(p), 1)
        self.assertIn("Swatinem/rust-cache is pinned to 'v2', not a commit SHA", p[0])
        p = cw.problems_in("release.yml", GOOD.replace(f"rust-cache@{SHA} # v2", "rust-cache@main"))
        self.assertIn("pinned to 'main'", p[0])
        p = cw.problems_in("release.yml", GOOD.replace(f"action-gh-release@{SHA} # v3", f"action-gh-release@{SHA}"))
        self.assertEqual(len(p), 1)
        self.assertIn("has no '# <tag>' comment", p[0])
        # GitHub's own actions and local ones may stay on a tag or path.
        local = GOOD.replace("actions/checkout@v7", "./.github/actions/local")
        self.assertEqual(cw.problems_in("release.yml", local), [])

    def test_gitlab_mirror_keeps_credentials_out_of_remote_config(self):
        text = (ROOT / ".github" / "workflows" / "mirror-gitlab.yml").read_text(encoding="utf-8")
        # Clone uses the runner env var rather than inline expression interpolation.
        self.assertIn('git clone --bare "https://github.com/${GITHUB_REPOSITORY}.git" repo.git', text)
        self.assertNotIn("https://github.com/${{ github.repository }}.git", text)
        # The configured remote URL holds no credentials.
        remote_lines = [line.strip() for line in text.splitlines() if "git remote add gitlab" in line]
        self.assertEqual(remote_lines, ['git remote add gitlab "https://gitlab.com/LootJunkieAzza/NVForever.git"'])
        self.assertNotIn("${GITLAB_TOKEN}@gitlab.com", text)
        self.assertNotIn("GITHUB_ENV", text)
        self.assertNotIn("GITHUB_OUTPUT", text)
        # Auth header is masked before both force pushes and scoped per command.
        mask_idx = text.index('echo "::add-mask::$auth"')
        self.assertIn('auth=$(printf \'oauth2:%s\' "$GITLAB_TOKEN" | base64 -w 0)', text[:mask_idx])
        prefix = (
            'GIT_CONFIG_COUNT=1 '
            'GIT_CONFIG_KEY_0=http.https://gitlab.com/LootJunkieAzza/NVForever.git.extraheader '
            'GIT_CONFIG_VALUE_0="Authorization: Basic $auth" '
            'git push --force gitlab '
        )
        for refspec in ("'refs/heads/main:refs/heads/main'", "'refs/tags/*:refs/tags/*'"):
            push_cmd = prefix + refspec
            self.assertIn(push_cmd, text)
            self.assertLess(mask_idx, text.index(push_cmd))
        push_lines = [line.strip() for line in text.splitlines() if "git push --force gitlab" in line]
        self.assertEqual(len(push_lines), 2)
        for line in push_lines:
            self.assertTrue(line.startswith(prefix), line)


if __name__ == "__main__":
    unittest.main()
