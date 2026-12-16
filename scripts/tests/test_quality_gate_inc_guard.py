#!/usr/bin/env python3
"""scripts/quality-gate.py 的 .inc 清零硬守卫单测（issue #527 B4）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v
    python3 scripts/tests/test_quality_gate_inc_guard.py

硬验收覆盖：
- 基线（无 .inc）→ 通过；
- 临时目录存在 .inc → 守卫判红并报出仓库相对路径；
- 显式豁免（INC_ALLOWLIST 精确路径）被限定：豁免路径放行，其余 .inc 仍红，
  且不按 basename/前缀放宽；
- 构建/依赖目录（target/node_modules 等）里的第三方 .inc 不算仓库源码；
- 真实仓库根目录当前全仓 .inc=0，守卫函数必须通过。
"""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GATE_PATH = ROOT / "scripts" / "quality-gate.py"


def load_gate():
    spec = importlib.util.spec_from_file_location("quality_gate_b4", GATE_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["quality_gate_b4"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


gate = load_gate()


def write_file(root: Path, rel: str, content: str = "") -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


class IncGuardTests(unittest.TestCase):
    def setUp(self) -> None:
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self) -> None:
        self._td.cleanup()

    def test_no_inc_baseline_passes(self) -> None:
        write_file(self.root, "ui/src-tauri/src/core_bridge/mod.rs", "// rs module\n")
        write_file(self.root, "scripts/quality-gate.py", "# gate\n")
        self.assertEqual(gate.find_inc_source_files(self.root), [])
        self.assertEqual(gate.check_no_inc_sources(self.root), [])

    def test_stray_inc_fails_and_reports_path(self) -> None:
        inc_rel = "ui/src-tauri/src/core_bridge/legacy.inc"
        write_file(self.root, inc_rel, "// old include\n")
        # 扫描器必须返回该相对路径。
        self.assertEqual(gate.find_inc_source_files(self.root), [inc_rel])
        # 问题列表必须判红、点名路径，并给出"不得回潮/转 .rs"提示。
        problems = gate.check_no_inc_sources(self.root)
        self.assertTrue(problems, "存在源码 .inc 时守卫必须判红")
        joined = "\n".join(problems)
        self.assertIn(inc_rel, joined)
        self.assertIn("不得回潮", joined)
        self.assertIn(".rs", joined)

    def test_multiple_inc_listed_sorted(self) -> None:
        write_file(self.root, "crates/a/x.inc", "a")
        write_file(self.root, "ui/b.inc", "b")
        found = gate.find_inc_source_files(self.root)
        self.assertEqual(found, sorted(found))
        self.assertEqual(len(found), 2)

    def test_allowlist_exact_path_scoped(self) -> None:
        allowed = "ui/src-tauri/src/core_bridge/kept.inc"
        other = "crates/other/new.inc"
        write_file(self.root, allowed, "x")
        write_file(self.root, other, "y")

        # 无豁免：两个都报。
        self.assertEqual(len(gate.find_inc_source_files(self.root)), 2)

        # 仅豁免精确路径：allowed 放行，other 仍被报红。
        found = gate.find_inc_source_files(self.root, allowlist=frozenset({allowed}))
        self.assertEqual(found, [other])
        problems = gate.check_no_inc_sources(self.root, allowlist=frozenset({allowed}))
        self.assertTrue(any(other in p for p in problems), problems)
        self.assertFalse(any(allowed in p for p in problems), problems)

        # 两个都在豁免集合内 → 通过。
        self.assertEqual(
            gate.check_no_inc_sources(self.root, allowlist=frozenset({allowed, other})),
            [],
        )

    def test_allowlist_does_not_match_basename_or_prefix(self) -> None:
        # 豁免必须按精确仓库相对路径匹配：同名 basename 的另一个文件不得被豁免，
        # 前缀目录也不得整体放行。
        write_file(self.root, "ui/foo.inc", "a")
        write_file(self.root, "crates/foo.inc", "b")
        found = gate.find_inc_source_files(self.root, allowlist=frozenset({"ui/foo.inc"}))
        self.assertEqual(found, ["crates/foo.inc"])

    def test_pruned_build_dirs_not_flagged(self) -> None:
        # target/node_modules 等构建/依赖目录里的第三方 .inc 不属于本仓库源码。
        write_file(self.root, "target/debug/dep.inc", "x")
        write_file(self.root, "node_modules/pkg/x.inc", "y")
        write_file(self.root, "dist/assets/gen.inc", "z")
        self.assertEqual(gate.find_inc_source_files(self.root), [])

    def test_case_insensitive_suffix(self) -> None:
        write_file(self.root, "ui/UPPER.INC", "x")
        self.assertEqual(gate.find_inc_source_files(self.root), ["ui/UPPER.INC"])


class RealRepoBaselineTests(unittest.TestCase):
    def test_real_repo_has_zero_inc(self) -> None:
        # 真实仓库根目录：B1–B2 清零后全仓源码 .inc=0，守卫函数必须通过。
        self.assertEqual(gate.check_no_inc_sources(ROOT), [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
