#!/usr/bin/env python3
"""Unit tests for invariant-first quality-gate rules (Issue #564 item 4)."""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GATE_PATH = ROOT / "scripts" / "quality-gate.py"


def load_gate():
    spec = importlib.util.spec_from_file_location("quality_gate_rules_mod", GATE_PATH)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules["quality_gate_rules_mod"] = mod
    spec.loader.exec_module(mod)
    return mod


class QualityGateRulesTest(unittest.TestCase):
    def test_all_metrics_are_advisory_during_refactor(self) -> None:
        gate = load_gate()
        # 2026-12-25 重构期：所有形态/复杂度/体量指标只告警，不阻断。
        self.assertEqual(gate.DIFF_BLOCKING_METRICS, frozenset())
        for key in (
            "count_len_gt60",
            "count_len_gt100",
            "count_nest_gt3",
            "dup_windows",
            "magic_total",
            "cognitive_total",
            "impl_blocks_total",
            "prod_files_over_800",
            "prod_files_over_1200",
            "test_files_over_1200_count",
        ):
            self.assertNotIn(key, gate.DIFF_BLOCKING_METRICS)

    def test_evaluate_monolith_caps_blocks_over_1200_and_respects_allowlist(self) -> None:
        gate = load_gate()
        current = {
            "files_over_1200": ["crates/a/src/huge.rs", "crates/b/src/exempt.rs"],
            "file_lines": {"crates/a/src/huge.rs": 1280, "crates/b/src/exempt.rs": 1350},
            "test_files_over_1200": ["crates/a/tests/huge_test.rs"],
            "test_file_lines": {"crates/a/tests/huge_test.rs": 1400},
        }
        failures = gate.evaluate_monolith_caps(
            current,
            allowed_prod={"crates/b/src/exempt.rs"},
            allowed_test=set(),
        )
        self.assertEqual(len(failures), 2)
        self.assertTrue(any("crates/a/src/huge.rs" in f for f in failures))
        self.assertTrue(any("crates/a/tests/huge_test.rs" in f for f in failures))
        self.assertFalse(any("crates/b/src/exempt.rs" in f for f in failures))

    def test_full_mode_invariant_guards_include_core_invariants(self) -> None:
        gate = load_gate()
        names = [name for name, _cmd, _opt in gate.full_mode_invariant_guards()]
        self.assertTrue(any("dep_graph_guard" in n for n in names))
        self.assertTrue(any("count_unwraps" in n for n in names))
        self.assertTrue(any("check-ffi-surface" in n for n in names))
        self.assertTrue(any("check-contract-authority" in n for n in names))


if __name__ == "__main__":
    unittest.main()
