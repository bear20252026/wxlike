#!/usr/bin/env python3
"""Unit tests for scripts/arch_hotspots.py."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import arch_hotspots  # noqa: E402


class ArchHotspotsUnitTest(unittest.TestCase):
    def test_is_prod_source_filters_tests_and_non_source(self) -> None:
        self.assertTrue(arch_hotspots.is_prod_source("crates/platform/src/lib.rs"))
        self.assertTrue(arch_hotspots.is_prod_source("apps/mobile-android/app/src/main/Foo.kt"))
        self.assertTrue(arch_hotspots.is_prod_source("apps/desktop-web/src/win/main.tsx"))

        self.assertFalse(arch_hotspots.is_prod_source("crates/platform/tests/foo.rs"))
        self.assertFalse(arch_hotspots.is_prod_source("apps/desktop-web/src/win/foo.test.tsx"))
        self.assertFalse(arch_hotspots.is_prod_source("apps/mobile-android/app/src/test/FooTest.kt"))
        self.assertFalse(arch_hotspots.is_prod_source("docs/README.md"))
        self.assertFalse(arch_hotspots.is_prod_source("archive/flutter-mobile/lib/main.dart"))

    def test_module_of_groups_by_crate_or_app(self) -> None:
        self.assertEqual(
            arch_hotspots.module_of("crates/features/identity/src/refresh.rs"),
            "crates/features/identity",
        )
        self.assertEqual(arch_hotspots.module_of("crates/platform/src/lib.rs"), "crates/platform")
        self.assertEqual(arch_hotspots.module_of("apps/mobile-android/a.kt"), "apps/mobile-android")
        self.assertEqual(arch_hotspots.module_of("server/src/main.rs"), "server")

    def test_file_metrics_detects_smells_and_allows_clean_code(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            bad_rs = root / "bad.rs"
            bad_rs.write_text(
                "struct S { map: Arc<Mutex<HashMap<String, i64>>> }\n"
                "fn run() { tokio::spawn(async move { loop { work().await; } }); }\n",
                encoding="utf-8",
            )
            lines, _branches, smells = arch_hotspots.file_metrics(root, "bad.rs")
            self.assertEqual(lines, 2)
            self.assertIn("unbounded_mutex_hashmap", smells)
            self.assertIn("unbounded_spawn_loop", smells)

            clean_rs = root / "clean.rs"
            clean_rs.write_text(
                "struct S { map: Arc<Mutex<HashMap<String, i64>>> }\n"
                "impl S { fn gc(&self) { self.map.lock().retain(|_, _| true); } }\n"
                "fn run() { tokio::spawn(async move { loop { tokio::select! { _ = shutdown() => break } } }); }\n",
                encoding="utf-8",
            )
            _, _, clean_smells = arch_hotspots.file_metrics(root, "clean.rs")
            self.assertEqual(clean_smells, [])

            bad_kt = root / "bad.kt"
            bad_kt.write_text("fun f() { try { a() } catch (e: Exception) {} }\n", encoding="utf-8")
            _, _, kt_smells = arch_hotspots.file_metrics(root, "bad.kt")
            self.assertEqual(kt_smells, ["empty_catch×1"])

    def test_analyze_detects_hotspots_and_cross_module_coupling(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            self._git(repo, "init")
            self._git(repo, "config", "user.email", "test@example.com")
            self._git(repo, "config", "user.name", "Test User")

            a = repo / "crates" / "ffi" / "src" / "lifecycle.rs"
            b = repo / "apps" / "mobile-android" / "Core.kt"
            a.parent.mkdir(parents=True, exist_ok=True)
            b.parent.mkdir(parents=True, exist_ok=True)

            for i in range(3):
                a.write_text(f"pub fn step_{i}() {{ if true {{}} }}\n", encoding="utf-8")
                b.write_text(f"fun step{i}() {{ if (true) {{}} }}\n", encoding="utf-8")
                self._git(repo, "add", ".")
                self._git(repo, "commit", "-m", f"change {i}")

            report = arch_hotspots.analyze(
                root=repo, days=30, top=10, min_cochange=3, max_commit_files=30
            )
            self.assertEqual(report["commits_scanned"], 3)
            self.assertEqual(len(report["hotspots"]), 2)
            self.assertEqual(len(report["cross_module_file_couplings"]), 1)
            pair = report["cross_module_file_couplings"][0]
            self.assertEqual(pair["co_changes"], 3)
            self.assertEqual(pair["ratio"], 1.0)

            cli = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "arch_hotspots.py"), "--root", str(repo), "--json"],
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
            self.assertEqual(cli.returncode, 0, cli.stderr)
            parsed = json.loads(cli.stdout)
            self.assertEqual(parsed["commits_scanned"], 3)

    @staticmethod
    def _git(repo: Path, *args: str) -> None:
        res = subprocess.run(
            ["git", "-C", str(repo), *args],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=False,
        )
        if res.returncode != 0:
            raise AssertionError(f"git {' '.join(args)} failed: {res.stderr}")


if __name__ == "__main__":
    unittest.main()
