#!/usr/bin/env python3
"""M-51 回归：测试不得再靠 skip / 恒真断言 / 静态正则假装通过。"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def _read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class TestTruthTest(unittest.TestCase):
    def test_ffi_smoke_missing_library_is_blocking(self) -> None:
        text = _read("archive/flutter-mobile/test/ffi_smoke_test.dart")
        self.assertIn("setUpAll", text)
        self.assertIn("这是阻断项，不再 skip", text)
        self.assertNotIn("skip: reason", text)
        self.assertIn("fail(", text)

    def test_timeline_flush_assertion_can_fail(self) -> None:
        text = _read("archive/flutter-mobile/test/g12/timeline_test.dart")
        self.assertNotIn("flushCalls, greaterThanOrEqualTo(0)", text)
        self.assertIn("flushCalls, 1", text)
        self.assertIn("onSignal(ChatSignal.resumed)", text)

    def test_qr_source_guard_strips_comments(self) -> None:
        text = _read("archive/flutter-mobile/test/g12/qr_flow_test.dart")
        self.assertIn("_withoutDartComments", text)
        self.assertIn("_withoutDartComments(root.readAsStringSync())", text)

    def test_catalog_drift_contract_is_required(self) -> None:
        text = _read("ui/src-tauri/tests/catalog_drift.rs")
        self.assertNotIn('eprintln!("SKIP', text)
        self.assertIn("前端契约缺失，无法核对 dispatch 面", text)
        self.assertIn("找不到 ACTIONS 常量", text)

    def test_secret_forward_covers_both_production_fields(self) -> None:
        text = _read("ui/src-tauri/tests/secret_chat.rs")
        self.assertIn('["origin_conv", "from_conv"]', text)
        self.assertIn("source_field", text)


if __name__ == "__main__":
    unittest.main()
