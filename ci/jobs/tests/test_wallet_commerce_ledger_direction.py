#!/usr/bin/env python3
"""#571 方向 3 阶段 2：wallet -> commerce -> ledger 单向资金链守卫自测。

钉死 scripts/dep_graph_guard.py 的 FORBIDDEN_EDGES：
- 允许 platform（wallet 账户余额域）-> commerce（订单/红包）-> ledger（复式记账）
  的正向链；
- 禁止 commerce 反向依赖 platform、ledger 反向依赖 commerce/platform，
  以及 platform 跳过 commerce 直连 ledger（跨层直连）。

任一规则被删除或放宽，对应的合成图用例即红；真实仓库用例保证当前 main 合规。
"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
GUARD = ROOT / "scripts" / "dep_graph_guard.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("dep_graph_guard_wcl", GUARD)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def pkg(name: str, deps: list[str]) -> dict:
    return {
        "id": f"path+file:///repo#{name}",
        "name": name,
        "dependencies": [{"name": d, "kind": None} for d in deps],
    }


def metadata(packages: list[dict]) -> dict:
    return {
        "workspace_members": [p["id"] for p in packages],
        "packages": packages,
    }


class WalletCommerceLedgerDirectionTest(unittest.TestCase):
    def run_guard(self, meta: dict) -> subprocess.CompletedProcess:
        with tempfile.TemporaryDirectory() as td:
            f = Path(td) / "meta.json"
            f.write_text(json.dumps(meta), encoding="utf-8")
            # 合成图自测用空 SEAM 台账隔离真实接线基线。
            empty = Path(td) / "wiring.json"
            empty.write_text('{"seams": []}', encoding="utf-8")
            # 同样隔离真实孤儿基线（合成小图不含真实基线成员）。
            empty_orphans = Path(td) / "orphans.json"
            empty_orphans.write_text('{"orphans": []}', encoding="utf-8")
            return subprocess.run(
                [sys.executable, str(GUARD), "--metadata", str(f),
                 "--wiring-baseline", str(empty),
                 "--orphan-baseline", str(empty_orphans)],
                capture_output=True, text=True,
            )

    def test_rules_registered_in_guard(self):
        guard = load_guard()
        self.assertIn("wxlike-ledger", guard.FORBIDDEN_EDGES["wxlike-platform"])
        self.assertIn("wxlike-platform", guard.FORBIDDEN_EDGES["wxlike-commerce"])
        self.assertIn("wxlike-commerce", guard.FORBIDDEN_EDGES["wxlike-ledger"])
        self.assertIn("wxlike-platform", guard.FORBIDDEN_EDGES["wxlike-ledger"])

    def test_forward_chain_platform_commerce_ledger_allowed(self):
        # server 是组合根；platform(wallet) -> commerce -> ledger 为允许的单向链。
        meta = metadata([
            pkg("wxlike-server", ["wxlike-platform"]),
            pkg("wxlike-platform", ["wxlike-commerce"]),
            pkg("wxlike-commerce", ["wxlike-ledger"]),
            pkg("wxlike-ledger", []),
        ])
        r = self.run_guard(meta)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_commerce_must_not_reach_back_into_platform(self):
        meta = metadata([
            pkg("wxlike-server", ["wxlike-commerce"]),
            pkg("wxlike-commerce", ["wxlike-platform"]),
            pkg("wxlike-platform", []),
        ])
        r = self.run_guard(meta)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("layering: wxlike-commerce -> wxlike-platform", r.stdout)

    def test_ledger_must_not_depend_on_commerce(self):
        meta = metadata([
            pkg("wxlike-server", ["wxlike-ledger"]),
            pkg("wxlike-ledger", ["wxlike-commerce"]),
            pkg("wxlike-commerce", []),
        ])
        r = self.run_guard(meta)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("layering: wxlike-ledger -> wxlike-commerce", r.stdout)

    def test_ledger_must_not_depend_on_platform(self):
        meta = metadata([
            pkg("wxlike-server", ["wxlike-ledger"]),
            pkg("wxlike-ledger", ["wxlike-platform"]),
            pkg("wxlike-platform", []),
        ])
        r = self.run_guard(meta)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("layering: wxlike-ledger -> wxlike-platform", r.stdout)

    def test_platform_must_not_skip_commerce_directly_to_ledger(self):
        meta = metadata([
            pkg("wxlike-server", ["wxlike-platform"]),
            pkg("wxlike-platform", ["wxlike-ledger"]),
            pkg("wxlike-ledger", []),
        ])
        r = self.run_guard(meta)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("layering: wxlike-platform -> wxlike-ledger", r.stdout)

    def test_real_repo_keeps_chain_direction(self):
        # 真实仓库：commerce -> ledger 已接线，反向/跨层边当前不存在，守卫必须绿。
        r = subprocess.run(
            [sys.executable, str(GUARD)], capture_output=True, text=True, cwd=ROOT
        )
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
