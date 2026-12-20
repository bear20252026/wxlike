#!/usr/bin/env python3
"""#681 第 2 项之 3：合并入口 ``scripts/release/version-lint.mjs`` 的单测。

``version-lint.mjs`` 是 release 版本校验的唯一入口（源值校验 + 原
check-version-convergence.py 的结构/策略检查）。本测试覆盖：

1. 真实仓库干净运行 exit 0（node + cargo 可用时；cargo metadata 走 --locked）；
2. 临时 fixture 干净运行 exit 0（假 cargo 脚本，零网络、零真实 Rust 工具链）；
3. 结构缺项失败：删除 desktop 必需 source id、android enforce=false、缺分轨文档；
4. 版本漂移失败（VERSION 与源值不一致）；
5. cargo metadata fail-closed：缺包、--locked 锁不闭合、cargo 二进制缺失；
6. ``--json`` 报告在通过/失败时均可解析且字段完整；
7. disabled 平台（flutter-legacy）源文件缺失只 WARN，不令 exit 非零。

环境注意：若找不到 node 则整个 TestCase ``skipTest``；fixture 用例通过假 cargo
脚本运行，不依赖真实 cargo/网络。真实仓库用例需要 cargo，且不加 ``--offline``，
以便在 CI 冷缓存时允许 cargo 解析 crates.io index（``--locked`` 仍保证不改锁文件）。
本地/CI 有 node 时运行：

    python3 -m unittest scripts.tests.test_version_lint -v
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
MJS = REPO_ROOT / "scripts" / "release" / "version-lint.mjs"
NODE = shutil.which("node")

# 假 cargo：模拟 `cargo metadata --format-version 1 --locked ...` 的关键行为。
FAKE_CARGO = """#!/usr/bin/env python3
import json, os, sys
if os.environ.get("FAKE_CARGO_LOCK_FAIL") == "1":
    sys.stderr.write(
        "error: cannot update the lock file because --locked was passed to prevent this\\n"
    )
    sys.exit(101)
if os.environ.get("FAKE_CARGO_BAD_JSON") == "1":
    sys.stdout.write("this is not json\\n")
    sys.exit(0)
if os.environ.get("FAKE_CARGO_NO_PACKAGE") == "1":
    sys.stdout.write(json.dumps({"packages": []}))
    sys.exit(0)
version = os.environ.get("FAKE_CARGO_VERSION", "0.6.0")
sys.stdout.write(json.dumps({"packages": [{"name": "wxlike-ui", "version": version}]}))
"""


def fixture_platforms_doc() -> dict:
    """构造满足全部结构/策略检查的最小 platforms.json（desktop 五源 + android + flutter）。"""
    return {
        "primary": "desktop",
        "platforms": {
            "desktop": {
                "track": "desktop",
                "enforce": True,
                "versionRef": "VERSION",
                "note": "桌面主轨 fixture",
                "sources": [
                    {
                        "id": "desktop-package-json",
                        "type": "regex",
                        "file": "apps/desktop-web/package.json",
                        "pattern": r'"version"\s*:\s*"([^"]+)"',
                        "expected": "VERSION",
                    },
                    {
                        "id": "desktop-tauri-conf",
                        "type": "regex",
                        "file": "ui/src-tauri/tauri.conf.json",
                        "pattern": r'"version"\s*:\s*"([^"]+)"',
                        "expected": "VERSION",
                    },
                    {
                        "id": "desktop-tauri-macos-conf",
                        "type": "regex",
                        "file": "ui/src-tauri/tauri.macos.conf.json",
                        "pattern": r'"version"\s*:\s*"([^"]+)"',
                        "expected": "VERSION",
                    },
                    {
                        "id": "desktop-tauri-cargo",
                        "type": "cargo_metadata",
                        "file": "ui/src-tauri/Cargo.toml",
                        "package": "wxlike-ui",
                        "expected": "VERSION",
                    },
                    {
                        "id": "desktop-about-mechanism",
                        "type": "contains",
                        "file": "apps/desktop-web/src/win/pages/settings/settings-real.tsx",
                        "pattern": "VITE_APP_VERSION",
                        "expected": "present",
                    },
                ],
            },
            "android": {
                "track": "android",
                "enforce": True,
                "versionRef": "platform:android.version",
                "version": "0.6.1",
                "versionCode": 9,
                "note": "有意分轨：Android 原生壳独立版本线",
                "sources": [
                    {
                        "id": "android-version-name",
                        "type": "regex",
                        "file": "apps/mobile-android/app/build.gradle.kts",
                        "pattern": r'versionName\s*=\s*"([^"]+)"',
                        "expected": "platform:android.version",
                    },
                    {
                        "id": "android-version-code",
                        "type": "regex",
                        "file": "apps/mobile-android/app/build.gradle.kts",
                        "pattern": r"versionCode\s*=\s*(\d+)",
                        "expected": "platform:android.versionCode",
                    },
                ],
            },
            "flutter-legacy": {
                "track": "flutter-legacy",
                "enforce": False,
                "versionRef": "platform:flutter-legacy.version",
                "version": "1.0.0+1",
                "note": "退役旧树盘点",
                "sources": [
                    {
                        "id": "flutter-legacy-pubspec-version",
                        "type": "regex",
                        "file": "apps/mobile/pubspec.yaml",
                        "pattern": r'^version:\s*"?([^"\s]+)',
                        "expected": "platform:flutter-legacy.version",
                    }
                ],
            },
        },
    }


def write_fixture(root: Path, platforms_doc: dict | None = None) -> None:
    """在 root 下写出一个干净、可通过的最小仓库 fixture。"""
    root.mkdir(parents=True, exist_ok=True)

    def w(rel: str, content: str) -> None:
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")

    w("VERSION", "0.6.0\n")
    w(
        "scripts/release/platforms.json",
        json.dumps(platforms_doc or fixture_platforms_doc(), ensure_ascii=False, indent=2) + "\n",
    )
    w("apps/desktop-web/package.json", '{"name": "desktop-web", "version": "0.6.0"}\n')
    w("ui/src-tauri/tauri.conf.json", '{"version": "0.6.0"}\n')
    w("ui/src-tauri/tauri.macos.conf.json", '{"version": "0.6.0"}\n')
    w(
        "apps/desktop-web/src/win/pages/settings/settings-real.tsx",
        "export const VITE_APP_VERSION = import.meta.env.VITE_APP_VERSION;\n",
    )
    w("ui/src-tauri/Cargo.toml", '[package]\nname = "wxlike-ui"\nversion = "0.6.0"\n')
    w(
        "apps/mobile-android/app/build.gradle.kts",
        "android {\n    defaultConfig {\n        versionCode = 9\n        versionName = \"0.6.1\"\n    }\n}\n",
    )
    w("docs/release/version-tracks.md", "# 版本分轨策略\n\nAndroid 为有意分轨。\n")
    w("apps/mobile/pubspec.yaml", "name: mobile\nversion: 1.0.0+1\n")

    bin_dir = root / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    cargo = bin_dir / "cargo"
    cargo.write_text(FAKE_CARGO, encoding="utf-8")
    cargo.chmod(0o755)


def run_lint(
    root: Path,
    *,
    json_mode: bool = False,
    extra_env: dict[str, str] | None = None,
    prepend_fake_cargo: bool = True,
    clean_path: bool = False,
) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env.pop("CARGO", None)
    if clean_path:
        # 模拟 cargo 完全缺失：PATH 只保留 node 所在目录，HOME 指向空目录。
        env["PATH"] = str(Path(NODE).parent)
        env["HOME"] = str(root / "fakehome")
        (root / "fakehome").mkdir(parents=True, exist_ok=True)
    elif prepend_fake_cargo:
        env["PATH"] = str(root / "bin") + os.pathsep + env.get("PATH", "")
    if extra_env:
        env.update(extra_env)
    cmd = [NODE, str(MJS), "--root", str(root)]
    if json_mode:
        cmd.append("--json")
    return subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        env=env,
        timeout=120,
        check=False,
    )


@unittest.skipUnless(NODE, "audit-python 等纯 Python 环境无 node，version-lint.mjs 用例跳过")
class VersionLintMjsTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="version-lint-fixture-")
        self.root = Path(self._tmp.name)
        write_fixture(self.root)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def combined(self, proc: subprocess.CompletedProcess[str]) -> str:
        return proc.stdout + proc.stderr

    def test_clean_fixture_passes(self) -> None:
        proc = run_lint(self.root)
        self.assertEqual(proc.returncode, 0, msg=self.combined(proc))
        self.assertIn("RESULT: PASS", proc.stdout)
        self.assertIn("desktop-required-sources", proc.stdout)
        self.assertIn("android-note-track", proc.stdout)

    def test_real_repo_passes_when_cargo_available(self) -> None:
        cargo_on_path = shutil.which("cargo")
        home_cargo = Path.home() / ".cargo" / "bin" / ("cargo.exe" if os.name == "nt" else "cargo")
        if not cargo_on_path and not home_cargo.exists():
            self.skipTest("真实仓库用例需要 cargo（cargo metadata --locked）；当前环境缺失")
        proc = run_lint(REPO_ROOT, prepend_fake_cargo=False)
        self.assertEqual(proc.returncode, 0, msg=self.combined(proc))
        self.assertIn("RESULT: PASS", proc.stdout)

    def test_structural_missing_desktop_source_id_fails(self) -> None:
        doc = fixture_platforms_doc()
        doc["platforms"]["desktop"]["sources"] = [
            s for s in doc["platforms"]["desktop"]["sources"]
            if s["id"] != "desktop-about-mechanism"
        ]
        write_fixture(self.root, doc)
        proc = run_lint(self.root)
        self.assertNotEqual(proc.returncode, 0)
        out = self.combined(proc)
        self.assertIn("desktop 缺少强制源", out)
        self.assertIn("desktop-about-mechanism", out)

    def test_android_enforce_false_fails(self) -> None:
        doc = fixture_platforms_doc()
        doc["platforms"]["android"]["enforce"] = False
        write_fixture(self.root, doc)
        proc = run_lint(self.root)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("android 平台必须 enforce=true", self.combined(proc))

    def test_missing_tracks_doc_fails(self) -> None:
        (self.root / "docs" / "release" / "version-tracks.md").unlink()
        proc = run_lint(self.root)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("version-tracks.md", self.combined(proc))
        self.assertIn("Android", self.combined(proc))

    def test_version_drift_fails(self) -> None:
        (self.root / "VERSION").write_text("0.6.1\n", encoding="utf-8")
        proc = run_lint(self.root)
        self.assertNotEqual(proc.returncode, 0)
        out = self.combined(proc)
        self.assertIn("版本不一致", out)
        self.assertIn("desktop-package-json", out)

    def test_android_gradle_mismatch_fails(self) -> None:
        gradle = self.root / "apps" / "mobile-android" / "app" / "build.gradle.kts"
        gradle.write_text(
            'android {\n    defaultConfig {\n        versionCode = 9\n        versionName = "0.6.2"\n    }\n}\n',
            encoding="utf-8",
        )
        proc = run_lint(self.root)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("versionName", self.combined(proc))

    def test_cargo_missing_package_fails_closed(self) -> None:
        proc = run_lint(self.root, extra_env={"FAKE_CARGO_NO_PACKAGE": "1"})
        self.assertNotEqual(proc.returncode, 0)
        out = self.combined(proc)
        self.assertIn("wxlike-ui", out)
        self.assertIn("未返回包", out)

    def test_cargo_lock_not_closed_fails_closed(self) -> None:
        proc = run_lint(self.root, extra_env={"FAKE_CARGO_LOCK_FAIL": "1"})
        self.assertNotEqual(proc.returncode, 0)
        out = self.combined(proc)
        self.assertIn("cargo metadata --locked 失败", out)
        self.assertIn("101", out)

    def test_cargo_bad_json_fails_closed(self) -> None:
        proc = run_lint(self.root, extra_env={"FAKE_CARGO_BAD_JSON": "1"})
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("JSON 解析失败", self.combined(proc))

    def test_cargo_binary_missing_fails_closed(self) -> None:
        proc = run_lint(self.root, clean_path=True)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("cargo", self.combined(proc))

    def test_json_report_clean_and_failure(self) -> None:
        ok_proc = run_lint(self.root, json_mode=True)
        self.assertEqual(ok_proc.returncode, 0, msg=ok_proc.stdout + ok_proc.stderr)
        report = json.loads(ok_proc.stdout)
        self.assertTrue(report["ok"])
        self.assertEqual(report["counts"]["structuralFailures"], 0)
        self.assertTrue(any(s["id"] == "desktop-tauri-cargo" and s["status"] == "PASS"
                           for s in report["sources"]))

        doc = fixture_platforms_doc()
        doc["platforms"]["android"]["enforce"] = False
        write_fixture(self.root, doc)
        bad_proc = run_lint(self.root, json_mode=True)
        self.assertNotEqual(bad_proc.returncode, 0)
        bad = json.loads(bad_proc.stdout)
        self.assertFalse(bad["ok"])
        self.assertTrue(any(c["id"] == "android-enforce" and c["status"] == "FAIL"
                            for c in bad["structural"]))
        self.assertTrue(bad["failures"])

    def test_disabled_platform_missing_source_is_warn_not_failure(self) -> None:
        # flutter-legacy enforce=false：其源文件缺失只降级 WARN，不影响 exit 0。
        (self.root / "apps" / "mobile" / "pubspec.yaml").unlink()
        proc = run_lint(self.root)
        self.assertEqual(proc.returncode, 0, msg=self.combined(proc))
        self.assertIn("WARN", proc.stdout)
        self.assertIn("flutter-legacy-pubspec-version", proc.stdout)


if __name__ == "__main__":
    unittest.main()
