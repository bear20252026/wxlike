#!/usr/bin/env python3
"""M-51 回归：测试不得再靠 skip / 恒真断言 / 静态正则假装通过。"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def _read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class TestTruthTest(unittest.TestCase):
    def test_dart_and_archived_flutter_shell_are_gone(self) -> None:
        # Dart/Flutter 已彻底删除：仓库不能残留 .dart 文件或归档壳（防止以 skip/旧测试充数）。
        self.assertFalse((ROOT / "archive/flutter-mobile").exists())
        self.assertEqual(list(ROOT.rglob("*.dart")), [])

    def test_catalog_drift_contract_is_required(self) -> None:
        text = _read("ui/src-tauri/tests/catalog_drift.rs")
        self.assertNotIn('eprintln!("SKIP', text)
        self.assertIn("前端契约缺失，无法核对 dispatch 面", text)
        self.assertIn("找不到 ACTIONS 常量", text)

    def test_secret_forward_covers_both_production_fields(self) -> None:
        # 转发源会话判定必须同时覆盖旧快照字段 origin_conv 与新桥字段 from_conv。
        text = _read("ui/desktop-core/src/app_state/messaging.rs")
        self.assertIn('.get("from_conv")', text)
        self.assertIn('.get("origin_conv")', text)


if __name__ == "__main__":
    unittest.main()
