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
        self.disabled = json.loads((POLICY / "disabled-jobs.json").read_text(encoding="utf-8"))
        self.gaps = json.loads((POLICY / "known-gaps.json").read_text(encoding="utf-8"))

    def test_status_is_unsupported_and_has_no_release_targets(self):
        self.assertFalse(self.support["supported"])
        self.assertEqual(self.support["release_targets"], [])
        self.assertEqual(self.support["shell"], "flutter-retired")
        self.assertEqual(self.support["native_shells"], "not-built")

    def test_every_mobile_build_job_is_declared_retired(self):
        retired = {(e["workflow"], e["job"]) for e in self.disabled["disabled"]}
        expected = {
            ("ci.yml", "flutter"),
            ("ci.yml", "android"),
            ("ci.yml", "ios"),
            ("release.yml", "android-release"),
            ("release.yml", "ios-release"),
        }
        self.assertEqual(retired & expected, expected)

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

        readme = (ROOT / "apps/mobile/README.md").read_text(encoding="utf-8")
        self.assertIn("发布状态：不受支持（unsupported）", readme)
        self.assertIn("不产出 APK/AAB/IPA", readme)

        main = (ROOT / "apps/mobile/lib/main.dart").read_text(encoding="utf-8")
        self.assertIn("不是受支持的移动端发布入口", main)
        self.assertIn("不得作为 native parity 证据", main)


if __name__ == "__main__":
    unittest.main()
