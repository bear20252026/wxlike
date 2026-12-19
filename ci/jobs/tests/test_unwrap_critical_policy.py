#!/usr/bin/env python3
"""unwrap-critical.json 清单一致性测试（#656）。

守卫 ``ci/jobs/build/check_added_unwraps.py`` 用该清单的 GlobSet 拦截关键生产
路径新增的 ``unwrap()/expect()``。清单里的**字面量文件路径**必须真实存在，
否则守卫会静默覆盖一个不存在的路径（陈旧条目）；glob 模式（含 ``*?[``）不做
磁盘存在性校验（它们面向未来文件/目录）。

零 cargo / 零网络：只做 JSON 解析与文件系统存在性检查。
"""

from __future__ import annotations

import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
POLICY = ROOT / "ci" / "jobs" / "policy" / "unwrap-critical.json"

# #656：以下三个旧的单文件路径在磁盘上已不存在（模块已拆为目录/改名），
# 必须从清单移除；对应的目录 glob 与 rtc 同名文件保留。
REMOVED_STALE_LITERALS = (
    "crates/core/src/crypto.rs",
    "crates/core/src/envelope.rs",
    "crates/core/src/e2ee.rs",
)
KEPT_GLOBS_AND_PATHS = (
    "crates/core/src/crypto/**",
    "crates/core/src/e2ee/**",
    "crates/rtc/src/e2ee.rs",
)


class UnwrapCriticalPolicyTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.data = json.loads(POLICY.read_text(encoding="utf-8"))
        cls.paths = list(cls.data.get("paths", []))

    def test_policy_is_non_empty_string_list(self):
        self.assertIsInstance(self.paths, list)
        self.assertTrue(self.paths, "unwrap-critical.json paths 不得为空")
        for entry in self.paths:
            self.assertIsInstance(entry, str)
            self.assertTrue(entry.strip(), "清单条目不得为空白字符串")

    def test_stale_core_literals_removed(self):
        for stale in REMOVED_STALE_LITERALS:
            self.assertNotIn(stale, self.paths, f"陈旧路径 {stale} 必须移除")

    def test_kept_globs_and_other_e2ee_file_remain(self):
        for kept in KEPT_GLOBS_AND_PATHS:
            self.assertIn(kept, self.paths, f"应保留 {kept}")

    def test_all_literal_paths_exist_on_disk(self):
        missing = [
            entry
            for entry in self.paths
            if not any(ch in entry for ch in "*?[") and not (ROOT / entry).is_file()
        ]
        self.assertEqual(missing, [], f"清单中的字面量路径不存在（陈旧条目）：{missing}")

    def test_guard_default_policy_points_at_this_file(self):
        # check_added_unwraps.py 的 --policy 默认值必须就是本文件，避免清单与守卫脱节。
        guard = (ROOT / "ci" / "jobs" / "build" / "check_added_unwraps.py").read_text(
            encoding="utf-8"
        )
        self.assertIn("unwrap-critical.json", guard)


if __name__ == "__main__":
    unittest.main()
