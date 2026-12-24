"""M-37：关键文档必须标明历史/当前边界，计数必须与代码同源。"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[3]


class HistoricalDocBannerTest(unittest.TestCase):
    def test_delivery_package_is_marked_frozen(self):
        guide = (ROOT / "docs/full-platform-delivery/wxlike_full_development_guide-v2.md").read_text(encoding="utf-8")
        head = "\n".join(guide.splitlines()[:20])
        self.assertIn("历史设计包", head)
        self.assertIn("d0bef13", head)
        self.assertIn("101 张", head)
        self.assertIn("不是当前实现状态", head)

        index = (ROOT / "docs/full-platform-delivery/README.md").read_text(encoding="utf-8")
        head = "\n".join(index.splitlines()[:20])
        self.assertIn("历史设计包", head)
        self.assertIn("101 张", head)
        self.assertNotIn("当前总册", index)

    def test_r5_report_is_marked_historical(self):
        text = (ROOT / "AUDIT_REPORT_R5.md").read_text(encoding="utf-8")
        head = "\n".join(text.splitlines()[:15])
        self.assertIn("历史审计快照", head)
        self.assertIn("e126222", head)
        self.assertIn("不是当前安全状态", head)
        self.assertIn("60895e18", head)

    def test_guide_task_count_matches_current_ledger(self):
        tasks = json.loads((ROOT / "docs/full-platform-delivery/tasks.json").read_text(encoding="utf-8"))
        count = len(tasks)
        guide = (ROOT / "docs/full-platform-delivery/wxlike_full_development_guide-v2.md").read_text(encoding="utf-8")
        self.assertIn(f"{count} 张", "\n".join(guide.splitlines()[:20]))


class CurrentDocTruthTest(unittest.TestCase):
    def test_adminx_platform_token_scope_is_unambiguous(self):
        text = (ROOT / "docs/adminx.md").read_text(encoding="utf-8")
        self.assertIn("身份治理必填", text)
        self.assertIn("不能复用静态读面令牌", text)
        self.assertIn("举报/审核 ops 直调仍校验平台静态 admin token", text)

    def test_p5_audio_is_not_claimed_device_verified(self):
        text = (ROOT / "docs/p5-report.md").read_text(encoding="utf-8")
        self.assertIn("未在真机验证", text)
        self.assertIn("不把这一项算作已验收", text)
        self.assertNotIn("需真机 | ✅", text)

    def test_threat_model_states_its_e2ee_scope(self):
        text = (ROOT / "docs/threat-model.md").read_text(encoding="utf-8")
        head = "\n".join(text.splitlines()[:12])
        self.assertIn("E2EE 威胁模型", head)
        self.assertIn("只覆盖 E2EE", head)
        self.assertIn("不宣称", head)

    def test_livekit_patchlog_hash_matches_registry(self):
        registry = json.loads((ROOT / "third_party/reviews/registry.json").read_text(encoding="utf-8"))
        # LiveKit 令牌已拆成目录模块：按"模块根"匹配，别把单文件布局写成契约。
        entry = next(
            f
            for f in registry["files"]
            if f["path"] in (
                "crates/rtc/src/token/livekit.rs",
                "crates/rtc/src/token/livekit/mod.rs",
            )
        )
        patchlog = (ROOT / entry["patchlog"]).read_text(encoding="utf-8")
        match = re.search(r"本地 sha256：`([0-9a-f]{64})`", patchlog)
        self.assertIsNotNone(match, "patchlog 缺本地 sha256")
        self.assertEqual(match.group(1), entry["local_sha256"])

    def test_ai_command_surface_counts_match_code(self):
        catalog = (ROOT / "crates/cmd/src/catalog/mod.rs").read_text(encoding="utf-8")
        # MCP server 已按职责拆成目录模块，别把文件布局写死成契约：
        # 在目录内递归找 META_TOOLS 声明，文件怎么再拆都不会误红。
        server_dir = ROOT / "crates/mcp/src/server"
        sources = (
            [p for p in sorted(server_dir.rglob("*.rs"))]
            if server_dir.is_dir()
            else [ROOT / "crates/mcp/src/server.rs"]
        )
        meta = None
        for path in sources:
            found = re.search(r"const META_TOOLS: \[&str; (\d+)\]", path.read_text(encoding="utf-8"))
            if found:
                meta = int(found.group(1))
                break
        self.assertIsNotNone(meta, "crates/mcp/src/server/** 里找不到 META_TOOLS 声明")
        commands = int(re.search(r"assert_eq!\(CATALOG\.len\(\), (\d+)", catalog).group(1))
        text = (ROOT / "docs/ai-command-surface.md").read_text(encoding="utf-8")
        self.assertIn(f"{commands} 条命令", text)
        self.assertIn(f"{commands + meta} 个 MCP tools", text)
        self.assertIn("历史分析", "\n".join(text.splitlines()[:10]))


if __name__ == "__main__":
    unittest.main()
