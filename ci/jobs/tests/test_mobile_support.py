"""M-28：移动端发布状态必须明确为 unsupported，退役作业不得冒充 native parity。"""

from __future__ import annotations

import json
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[3]
POLICY = ROOT / "ci/jobs/policy"


class MobileSupportStatusTest(unittest.TestCase):
    def setUp(self):
        self.support = json.loads((POLICY / "mobile-support.json").read_text(encoding="utf-8"))
        self.gaps = json.loads((POLICY / "known-gaps.json").read_text(encoding="utf-8"))

    def test_status_is_unsupported_and_has_no_release_targets(self):
        self.assertFalse(self.support["supported"])
        self.assertEqual(self.support["release_targets"], [])
        self.assertEqual(self.support["shell"], "native-kotlin-swift")
        self.assertEqual(self.support["native_shells"], "static-guards-only")

    # P2-8：原 test_every_mobile_build_job_is_declared_retired 已删除——其主语（ci.yml 的
    # flutter/android/ios 与 release.yml 的 android-release/ios-release 五个作业及其
    # disabled-jobs.json 台账条目）已随 apps/mobile 归档到 archive/flutter-mobile 而整体
    # 删除，守卫对象不复存在。台账「只减不增」，悬空条目会被 check_pins 判红。
    # 归档内容守卫由本文件 test_docs_and_shell_do_not_claim_supported 继续承担。

    def test_known_gap_cannot_be_closed_by_a_disabled_job(self):
        gap = next(g for g in self.gaps["gaps"] if g["id"] == "MOBILE-NATIVE-SHELLS")
        self.assertEqual(gap["status"], "open")
        self.assertEqual(gap["support_status"], "unsupported")
        self.assertIn("mobile-support.json", gap["evidence"])
        self.assertIn("disabled CI job", gap["evidence"])
        self.assertEqual(self.support["gap"], gap["id"])

    def test_docs_and_shell_do_not_claim_supported(self):
        docs = (ROOT / "docs/mobile-support.md").read_text(encoding="utf-8")
        self.assertIn("不受支持（unsupported）", docs)
        self.assertIn("不产出 APK/AAB/IPA", docs)
        self.assertIn("不得写成发布证据", docs)

        # Dart/Flutter 退役归档已彻底删除，不得回流。
        self.assertFalse((ROOT / "archive/flutter-mobile").exists())
        self.assertEqual(list(ROOT.rglob("*.dart")), [])


if __name__ == "__main__":
    unittest.main()
