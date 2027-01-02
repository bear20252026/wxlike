#!/usr/bin/env python3
"""issue #545 阶段 3：`pg-integration` 双后端 job 的接线静态断言。

真实 PostgreSQL 跑测只能在 CI 的 `services: postgres` 容器里发生（本机云主机无
postgres/cargo），本测试不执行 PG 测试，只钉住“接线点”，防止后续重构误删 job、
断 gate 依赖、漏 required 登记或把触发条件改回 full_tier 重门：

* 片段 ``ci/jobs/pg-integration/job.yml`` 定义聚焦 job：rust 域触发、postgres
  service、``WXLIKE_TEST_PG_URL``、复用 ``scripts/pg_apply_root_migrations.sh`` 与
  ``ci/jobs/build/pg_platform_tests.sh``，且无 ``continue-on-error``；
* 合成产物 ``ci/jobs/generated/ci.yml`` 携带同一 job；
* ``required-checks.json`` 登记、``audit/job.yml`` 的 gate ``needs`` 依赖、
  ``gate.py`` 兜底选路表同步；
* ``paths.json`` 的 rust 目标覆盖 ``crates/**`` 与 PG 迁移目录
  ``migrations/**``。
"""

from __future__ import annotations

import json
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"
JOB_NAME = "pg-integration"


class PgIntegrationWiringTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.fragment_path = JOBS / JOB_NAME / "job.yml"
        cls.generated_path = JOBS / "generated" / "ci.yml"
        cls.audit_path = JOBS / "audit" / "job.yml"
        cls.gate_py_path = JOBS / "build" / "gate.py"
        cls.required_path = JOBS / "policy" / "required-checks.json"
        cls.paths_path = JOBS / "policy" / "paths.json"

        cls.fragment = yaml.safe_load(cls.fragment_path.read_text(encoding="utf-8"))
        cls.generated = yaml.safe_load(cls.generated_path.read_text(encoding="utf-8"))
        cls.audit = yaml.safe_load(cls.audit_path.read_text(encoding="utf-8"))
        cls.required = json.loads(cls.required_path.read_text(encoding="utf-8"))
        cls.paths = json.loads(cls.paths_path.read_text(encoding="utf-8"))
        cls.gate_py = cls.gate_py_path.read_text(encoding="utf-8")

    def _fragment_job(self) -> dict:
        return self.fragment.get("jobs", {}).get(JOB_NAME, {})

    def _step_script(self, job: dict) -> str:
        # 同时拼接 run 脚本与步骤 env（如 APPLY_ASSERTS），避免只看 run 文本漏掉 env 接线。
        parts: list[str] = []
        for step in job.get("steps", []):
            parts.append(step.get("run", ""))
            for key, value in (step.get("env") or {}).items():
                parts.append(f"{key}={value}")
        return "\n".join(parts)

    def test_fragment_exists_and_defines_focused_rust_gated_job(self) -> None:
        self.assertTrue(self.fragment_path.is_file(), "pg-integration fragment missing")
        job = self._fragment_job()
        self.assertTrue(job, "fragment must define the pg-integration job")
        self.assertEqual(job.get("needs"), ["select"])
        # 聚焦作业只受 rust 域标志驱动，不被 full_tier 重门挡住（常规 crates 变更也跑）。
        if_expr = job.get("if", "")
        self.assertIn("needs.select.outputs.rust == 'true'", if_expr)
        self.assertNotIn("full_tier", if_expr)
        self.assertEqual(job.get("runs-on"), "ubuntu-latest")

    def test_fragment_uses_postgres_service_and_real_pg_url(self) -> None:
        job = self._fragment_job()
        postgres = job.get("services", {}).get("postgres", {})
        self.assertTrue(str(postgres.get("image", "")).startswith("postgres:"))
        self.assertEqual(postgres.get("env", {}).get("POSTGRES_DB"), "wxlike")
        self.assertIn("5432:5432", postgres.get("ports", []))
        # 健康检查必须真的探活，避免迁移在 PG 未就绪时启动。
        self.assertIn("pg_isready", postgres.get("options", ""))
        env = job.get("env", {})
        self.assertIn("WXLIKE_TEST_PG_URL", env)
        self.assertIn("postgresql://", env["WXLIKE_TEST_PG_URL"])

    def test_fragment_reuses_existing_migration_and_platform_test_scripts(self) -> None:
        job = self._fragment_job()
        script = self._step_script(job)
        # 复用根迁移编排（版本门控首跑 + REPLAY_IDEMPOTENT=1 幂等重跑），不内联复制 DDL。
        self.assertIn("scripts/pg_apply_root_migrations.sh", script)
        # APPLY_ASSERTS=1 回放 pg_migration_asserts*.sql。
        self.assertIn("APPLY_ASSERTS", script)
        # 复用平台 PG 测试入口（内部以 WXLIKE_TEST_PG_URL 真连 PG，0 执行即失败）。
        self.assertIn("ci/jobs/build/pg_platform_tests.sh", script)
        # 被复用的脚本必须随仓存在。
        self.assertTrue((ROOT / "scripts" / "pg_apply_root_migrations.sh").is_file())
        self.assertTrue((JOBS / "build" / "pg_platform_tests.sh").is_file())

    def test_fragment_has_no_continue_on_error(self) -> None:
        job = self._fragment_job()
        dumped = yaml.safe_dump(job, allow_unicode=True)
        self.assertNotIn("continue-on-error", dumped)

    def test_generated_workflow_carries_the_job(self) -> None:
        jobs = self.generated.get("jobs", {})
        self.assertIn(JOB_NAME, jobs, "compose 生成物必须包含 pg-integration")
        generated_job = jobs[JOB_NAME]
        dumped = yaml.safe_dump(generated_job, allow_unicode=True)
        self.assertIn("WXLIKE_TEST_PG_URL", dumped)
        self.assertIn("pg_platform_tests.sh", dumped)
        self.assertIn("scripts/pg_apply_root_migrations.sh", dumped)
        self.assertIn("postgres:", dumped)
        # 合成后的触发条件与片段一致（rust 域，无 full_tier）。
        self.assertIn("rust == 'true'", generated_job.get("if", ""))
        self.assertNotIn("full_tier", generated_job.get("if", ""))

    def test_required_checks_registers_the_job(self) -> None:
        self.assertIn(JOB_NAME, self.required.get("required", []))

    def test_gate_depends_on_the_job(self) -> None:
        gate_needs = self.audit.get("jobs", {}).get("gate", {}).get("needs", [])
        self.assertIn(JOB_NAME, gate_needs, "audit job 的 gate needs 必须包含 pg-integration")
        # required 列表必须是 gate needs 的子集（check_pins 运行时也强制，这里再钉一次）。
        for name in self.required.get("required", []):
            if name != "gate":
                self.assertIn(name, gate_needs, f"gate 缺少 required job {name}")

    def test_gate_fallback_select_flags_are_synced(self) -> None:
        # gate.py 动态从 generated/ci.yml 提取标志；兜底表也必须同源（parity 测试强制）。
        self.assertIn(f'"{JOB_NAME}": ["rust"]', self.gate_py)

    def test_paths_rust_target_covers_crates_and_pg_migrations(self) -> None:
        rust_targets = self.paths.get("targets", {}).get("rust", [])
        self.assertIn("crates/**", rust_targets)
        # PG 根迁移 SQL 是本 job 的输入，显式纳入 rust 触发而非仅靠 fail-safe 全量。
        self.assertIn("migrations/**", rust_targets)


if __name__ == "__main__":
    unittest.main()
