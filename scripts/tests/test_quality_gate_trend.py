#!/usr/bin/env python3
"""scripts/quality-gate.py #639 趋势回退可见性单测（零 cargo / 零探针）。

覆盖：
- collect_trend_regressions 复用净值口径、只归类相对基线上升的指标；
- format_trend_warning 产出醒目告警块；
- 新增趋势能力不得改动既有硬红线阈值（防"改阈值洗绿"）；
- --trend-strict 标志已接线（默认模式退出码不变，仅可选阻断路径）。

运行：
    python3 -m unittest scripts.tests.test_quality_gate_trend -v
"""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GATE_PATH = ROOT / "scripts" / "quality-gate.py"


def load_gate():
    spec = importlib.util.spec_from_file_location("quality_gate_trend_mod", GATE_PATH)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules["quality_gate_trend_mod"] = mod
    spec.loader.exec_module(mod)
    return mod


gate = load_gate()


class CollectTrendRegressionsTests(unittest.TestCase):
    def test_detects_net_increase_vs_baseline(self):
        base = {"magic_total": 10, "cognitive_total": 100}
        current = {"magic_total": 12, "cognitive_total": 90}
        rows = gate.collect_trend_regressions(base, current, {})
        by_key = {r["key"]: r for r in rows}
        self.assertIn("magic_total", by_key)
        self.assertEqual(by_key["magic_total"]["before"], 10)
        self.assertEqual(by_key["magic_total"]["now"], 12)
        self.assertEqual(by_key["magic_total"]["delta"], 2)
        # 下降的指标不得报为回退。
        self.assertNotIn("cognitive_total", by_key)

    def test_no_row_when_not_worse(self):
        base = {"magic_total": 10}
        current = {"magic_total": 10}
        self.assertEqual(gate.collect_trend_regressions(base, current, {}), [])

    def test_skips_missing_baseline_key(self):
        # 新指标基线缺键：跳过（首次 --update 落基线后才纳入）。
        base = {"magic_total": 5}
        current = {"magic_total": 9, "brand_new_metric": 1}
        rows = gate.collect_trend_regressions(base, current, {})
        self.assertEqual([r["key"] for r in rows], ["magic_total"])

    def test_uses_net_value_after_allowlist(self):
        # 当前原始值 10，豁免 2 条 → 净值 8；基线净值 5 → 回退 +3。
        base = {"magic_total": 5}
        current = {"magic_total": 10}
        allowlist = {"magic_total": ["a", "b"]}
        rows = gate.collect_trend_regressions(base, current, allowlist)
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["now"], 8)
        self.assertEqual(rows[0]["delta"], 3)

    def test_allowlist_can_make_net_not_regression(self):
        # 原始 6 但豁免 2 → 净 4，低于基线 5，不报回退。
        base = {"magic_total": 5}
        current = {"magic_total": 6}
        allowlist = {"magic_total": ["a", "b"]}
        self.assertEqual(gate.collect_trend_regressions(base, current, allowlist), [])

    def test_rows_carry_label(self):
        base = {"count_len_gt60": 1}
        current = {"count_len_gt60": 3}
        rows = gate.collect_trend_regressions(base, current, {})
        self.assertEqual(rows[0]["label"], "函数 >60 行")


class FormatTrendWarningTests(unittest.TestCase):
    def test_empty_rows_produce_no_block(self):
        self.assertEqual(gate.format_trend_warning([]), [])

    def test_warning_block_lists_baseline_to_current_and_hint(self):
        rows = [{
            "key": "magic_total", "label": "魔法数字总数",
            "before": 10, "now": 14, "delta": 4,
        }]
        lines = gate.format_trend_warning(rows)
        joined = "\n".join(lines)
        self.assertIn("趋势回退告警", joined)
        self.assertIn("魔法数字总数", joined)
        self.assertIn("magic_total", joined)
        self.assertIn("10 → 14", joined)
        self.assertIn("+4", joined)
        # 必须明确默认不阻断、给出严格路径。
        self.assertIn("不阻断", joined)
        self.assertIn("--trend-strict", joined)
        self.assertIn("--strict", joined)


class HardRedLinesUnchangedTests(unittest.TestCase):
    def test_existing_thresholds_not_relaxed(self):
        # #639 只加可见性/可选退出码，不得改既有硬红线数值。
        self.assertEqual(gate.FILE_HUGE_THRESHOLD, 1200)
        self.assertEqual(gate.FILE_LARGE_THRESHOLD, 800)
        self.assertEqual(gate.FILE_GROWTH_LINES, 50)
        for must_block in (
            "count_len_gt100", "count_nest_gt3",
            "prod_files_over_1200", "test_files_over_1200_count",
        ):
            self.assertIn(must_block, gate.DIFF_BLOCKING_METRICS)
        for advisory_only in (
            "magic_total", "cognitive_total", "dup_windows",
            "impl_blocks_total", "count_len_gt60", "prod_files_over_800",
        ):
            self.assertNotIn(advisory_only, gate.DIFF_BLOCKING_METRICS)

    def test_trend_strict_flag_wired_in_source(self):
        source = GATE_PATH.read_text(encoding="utf-8")
        self.assertIn("--trend-strict", source)
        self.assertIn("collect_trend_regressions", source)
        self.assertIn("format_trend_warning", source)
        # 默认模式不得因趋势告警直接 return 1：趋势阻断必须由显式 flag 触发。
        self.assertIn('trend_strict and advisories', source)


if __name__ == "__main__":
    unittest.main(verbosity=2)
