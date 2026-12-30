"""Android staging tests: tracked runtime assets only; no game files or local extras."""
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import re
import unittest
from unittest.mock import patch

SOURCE = Path(__file__).resolve().parents[1] / "build.py"
spec = importlib.util.spec_from_file_location("android_build", SOURCE)
build = importlib.util.module_from_spec(spec)
spec.loader.exec_module(build)


class StageTests(unittest.TestCase):
    def test_only_tracked_runtime_text_and_classic_casing_are_packaged(self):
        with tempfile.TemporaryDirectory(prefix="nvf-android-stage-") as name:
            root = Path(name)
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            casing = "engine/nvf-play/assets/dialogue/classic.png"
            for path, text in {"schemas/fnv/types.json": "{}", "lang/en.toml": "name='English'",
                               "schemas/local.json": "private", "schemas/image.png": "synthetic",
                               "schemas/game.bsa": "synthetic", casing: "casing fixture",
                               "engine/nvf-play/assets/dialogue/other.png": "not allow-listed"}.items():
                p = root / path
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(text)
            subprocess.run(["git", "add", "schemas/fnv/types.json", "lang/en.toml", "schemas/image.png",
                            "schemas/game.bsa", casing, "engine/nvf-play/assets/dialogue/other.png"],
                           cwd=root, check=True)
            with patch.object(build, "ROOT", root):
                build.stage_assets(root / "staged")
            actual = {str(p.relative_to(root / "staged")).replace("\\", "/") for p in (root / "staged").rglob("*") if p.is_file()}
            self.assertEqual(actual, {"schemas/fnv/types.json", "lang/en.toml", "dialogue/classic.png"})
            self.assertEqual((root / "staged/dialogue/classic.png").read_bytes(), (root / casing).read_bytes())
            self.assertEqual((root / "schemas/local.json").read_text(), "private")

    def test_android_import_requirements_match_the_engine(self):
        rust = (build.ROOT / "crates/fnv-install/src/lib.rs").read_text(encoding="utf-8")
        java = (build.ROOT / "android/app/src/main/java/org/nvforever/android/InstallConfig.java").read_text(encoding="utf-8")
        rust = re.search(r"pub const REQUIRED_DATA_FILES:.*?= \[(.*?)\];", rust, re.S).group(1)
        java = re.search(r"String\[\] REQUIRED = \{(.*?)\};", java, re.S).group(1)
        self.assertEqual(re.findall(r'"([^"\n]+)"', rust), re.findall(r'"([^"\n]+)"', java))

    def test_bad_ndk_fails_before_launching_a_build(self):
        with tempfile.TemporaryDirectory(prefix="nvf-android-ndk-") as name:
            with self.assertRaisesRegex(SystemExit, "compiler not found"):
                build.build_environment(Path(name), Path(name) / "target", 2)

    def test_android_version_tracks_engine_workspace_version(self):
        gradle = (build.ROOT / "android/app/build.gradle").read_text(encoding="utf-8")
        engine_toml = (build.ROOT / "engine/Cargo.toml").read_text(encoding="utf-8")
        root_toml = (build.ROOT / "Cargo.toml").read_text(encoding="utf-8")
        launcher_activity = (
            build.ROOT / "android/app/src/main/java/org/nvforever/android/LauncherActivity.java"
        ).read_text(encoding="utf-8")
        mobile_launcher = (
            build.ROOT / "android/app/src/main/java/org/nvforever/android/MobileLauncher.java"
        ).read_text(encoding="utf-8")

        def workspace_version(toml_text: str) -> str:
            in_section = False
            for line in toml_text.splitlines():
                stripped = line.strip()
                if stripped.startswith("["):
                    in_section = stripped == "[workspace.package]"
                    continue
                if in_section:
                    match = re.match(r'^version\s*=\s*"([^"]+)"', stripped)
                    if match:
                        return match.group(1)
            self.fail("Missing [workspace.package] version")

        version = workspace_version(engine_toml)
        self.assertEqual(version, workspace_version(root_toml))
        self.assertIn("../engine/Cargo.toml", gradle)
        self.assertNotIn("0.7.0-android-r10", gradle)
        self.assertNotRegex(gradle, r"\.getOrElse\(['\"]\d+\.\d+\.\d+")
        self.assertIn("getPackageManager().getPackageInfo(getPackageName(), 0).versionName", launcher_activity)
        self.assertIn("activity.installedVersion()", mobile_launcher)

        # Mirror the exact section and version regexes from android/app/build.gradle and
        # verify they handle single/double quotes and trailing TOML comments.
        section_re_match = re.search(r"section = \(trimmed =~ /(.+?)/\)\.matches\(\)", gradle)
        version_re_match = re.search(r"def m = \(trimmed =~ /(.+?)/\)", gradle)
        self.assertIsNotNone(section_re_match, "Expected section regex in build.gradle")
        self.assertIsNotNone(version_re_match, "Expected version regex in build.gradle")
        section_re = re.compile(section_re_match.group(1))
        version_re = re.compile(version_re_match.group(1))

        def parse_with_gradle_patterns(toml_text: str) -> str | None:
            in_section = False
            for line in toml_text.splitlines():
                stripped = line.strip()
                if stripped.startswith("["):
                    in_section = bool(section_re.match(stripped))
                    continue
                if in_section:
                    match = version_re.match(stripped)
                    if match:
                        return match.group(1) if match.group(1) is not None else match.group(2)
            return None

        self.assertEqual(parse_with_gradle_patterns(engine_toml), version)
        self.assertEqual(
            parse_with_gradle_patterns(
                "[package]\nversion = \"9.9.9\"\n"
                "[workspace.package] # comment\n"
                "version = '1.2.3-android-r4' # release note\n"
            ),
            "1.2.3-android-r4",
        )
        self.assertEqual(
            parse_with_gradle_patterns(
                "[workspace.package]\n"
                "version=\"2.3.4\" # double-quoted\n"
            ),
            "2.3.4",
        )
        self.assertIsNone(
            parse_with_gradle_patterns("[workspace.package.extra]\nversion = \"1.0.0\"\n")
        )


class BuildProfileTests(unittest.TestCase):
    def test_apk_stages_the_library_from_the_selected_cargo_profile(self):
        for flags, profile, cargo_flags in (
            ([], "android-dev", ["--profile", "android-dev"]),
            (["--release"], "release", ["--release"]),
        ):
            with self.subTest(profile=profile), tempfile.TemporaryDirectory() as name:
                root = Path(name)
                target = root / "target"
                ndk = root / "ndk"
                runtime = ndk / "toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib" / build.TARGET / "libc++_shared.so"
                runtime.parent.mkdir(parents=True)
                runtime.write_bytes(b"runtime")
                for candidate in ("android-dev", "release"):
                    library = target / build.TARGET / candidate / "libnvf_android.so"
                    library.parent.mkdir(parents=True)
                    library.write_text(candidate, encoding="utf-8")
                argv = ["build.py", "--ndk", str(ndk), "--target-dir", str(target), *flags]
                with (
                    patch.object(sys, "argv", argv),
                    patch.object(build, "ROOT", root),
                    patch.object(build.platform, "system", return_value="Linux"),
                    patch.object(build, "build_environment", return_value={}),
                    patch.object(build, "stage_assets"),
                    patch.object(build.subprocess, "run") as run,
                    patch("builtins.print") as output,
                ):
                    build.main()

                output.assert_called_once_with(root / "android/app/build/outputs/apk/debug/app-debug.apk")
                cargo, gradle = [call.args[0] for call in run.call_args_list]
                self.assertEqual(cargo, [
                    "cargo", "build", "--manifest-path", "engine/Cargo.toml", "-p", "nvf-android",
                    "--lib", "--target", build.TARGET, "--locked", *cargo_flags,
                ])
                self.assertEqual(gradle[-2:], [":app:clean", ":app:assembleDebug"])
                staged = root / "native-libs/arm64-v8a/libnvf_android.so"
                self.assertEqual(staged.read_text(encoding="utf-8"), profile)

    def test_cross_check_uses_release_only_when_requested(self):
        for flags in ([], ["--release"]):
            with (
                self.subTest(flags=flags),
                patch.object(sys, "argv", ["build.py", "--ndk", ".", "--check", "--tests", *flags]),
                patch.object(build, "build_environment", return_value={}),
                patch.object(build.subprocess, "run") as run,
            ):
                build.main()
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0], [
                "cargo", "check", "--manifest-path", "engine/Cargo.toml", "-p", "nvforever",
                "-p", "nvf-touch", "--lib", "--target", build.TARGET, "--locked", "--tests", *flags,
            ])


if __name__ == "__main__":
    unittest.main()
