#!/usr/bin/env python3
"""#684 Stage 3B-3f：`redis-integration` 双后端 job 的接线静态断言。

discovery 临时态（presence/nearby 网格、摇一摇匹配、nonce/限流、location_share
活跃会话）的 Redis 后端只能在 CI 的 `services: redis` 容器里真实跑测（本机云主机无
redis/cargo）。本测试不执行 Redis 测试，只钉住“接线点”，防止后续重构误删 job、
断 gate 依赖、漏 required 登记、把触发条件改回 full_tier 重门，或把测试改成
`#[ignore]`/`|| true` 静默跳过：

* 片段 ``ci/jobs/redis-integration/job.yml`` 定义聚焦 job：rust 域触发、redis
  service、``WXLIKE_TEST_REDIS_URL``、调用 ``ci/jobs/build/redis_discovery_tests.sh``，
  且无 ``continue-on-error``；
* 严格 runner 脚本固定 ``--features redis --test redis_discovery_redis -- redis_
  --test-threads=1``，并校验 executed>0 / failed=0 / cargo rc=0，无 ``|| true``；
* 测试二进制 ``server/tests/redis_discovery_redis.rs`` 为 feature 门控、含 ``redis_``
  用例且无 ``#[ignore]``；
* 合成产物 ``ci/jobs/generated/ci.yml`` 携带同一 job；
* ``required-checks.json`` 登记、``audit/job.yml`` 的 gate ``needs`` 依赖、
  ``gate.py`` 兜底选路表同步；
* ``paths.json`` 的 rust 目标覆盖 ``server/**``（Redis 测试位于 server/tests）。
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"
JOB_NAME = "redis-integration"
RUNNER = "ci/jobs/build/redis_discovery_tests.sh"
TEST_BIN = "server/tests/redis_discovery_redis.rs"


class RedisIntegrationWiringTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.fragment_path = JOBS / JOB_NAME / "job.yml"
        cls.generated_path = JOBS / "generated" / "ci.yml"
        cls.audit_path = JOBS / "audit" / "job.yml"
        cls.gate_py_path = JOBS / "build" / "gate.py"
        cls.required_path = JOBS / "policy" / "required-checks.json"
        cls.paths_path = JOBS / "policy" / "paths.json"
        cls.runner_path = ROOT / RUNNER
        cls.test_bin_path = ROOT / TEST_BIN

        cls.fragment = yaml.safe_load(cls.fragment_path.read_text(encoding="utf-8"))
        cls.generated = yaml.safe_load(cls.generated_path.read_text(encoding="utf-8"))
        cls.audit = yaml.safe_load(cls.audit_path.read_text(encoding="utf-8"))
        cls.required = json.loads(cls.required_path.read_text(encoding="utf-8"))
        cls.paths = json.loads(cls.paths_path.read_text(encoding="utf-8"))
        cls.gate_py = cls.gate_py_path.read_text(encoding="utf-8")
        cls.runner_text = cls.runner_path.read_text(encoding="utf-8")
        cls.test_bin_text = cls.test_bin_path.read_text(encoding="utf-8")

    def _fragment_job(self) -> dict:
        return self.fragment.get("jobs", {}).get(JOB_NAME, {})

    def _step_script(self, job: dict) -> str:
        # 同时拼接 run 脚本与步骤 env，避免只看 run 文本漏掉 env 接线。
        parts: list[str] = []
        for step in job.get("steps", []):
            parts.append(step.get("run", ""))
            for key, value in (step.get("env") or {}).items():
                parts.append(f"{key}={value}")
        return "\n".join(parts)

    def test_fragment_exists_and_defines_focused_rust_gated_job(self) -> None:
        self.assertTrue(self.fragment_path.is_file(), "redis-integration fragment missing")
        job = self._fragment_job()
        self.assertTrue(job, "fragment must define the redis-integration job")
        self.assertEqual(job.get("needs"), ["select"])
        if_expr = job.get("if", "")
        self.assertIn("needs.select.outputs.rust == 'true'", if_expr)
        self.assertNotIn("full_tier", if_expr)
        self.assertEqual(job.get("runs-on"), "ubuntu-latest")

    def test_fragment_uses_redis_service_and_real_redis_url(self) -> None:
        job = self._fragment_job()
        redis = job.get("services", {}).get("redis", {})
        self.assertTrue(str(redis.get("image", "")).startswith("redis:"))
        self.assertIn("6379:6379", redis.get("ports", []))
        # 健康检查必须真的探活，避免 Redis 未就绪时启动测试。
        self.assertIn("redis-cli ping", redis.get("options", ""))
        env = job.get("env", {})
        self.assertIn("WXLIKE_TEST_REDIS_URL", env)
        self.assertIn("redis://", env["WXLIKE_TEST_REDIS_URL"])

    def test_fragment_invokes_strict_runner_script(self) -> None:
        job = self._fragment_job()
        script = self._step_script(job)
        self.assertIn(RUNNER, script)
        self.assertTrue(self.runner_path.is_file(), "redis runner script missing")

    def test_runner_compiles_feature_and_enforces_executed_failed_rc(self) -> None:
        text = self.runner_text
        # 固定 feature 门控测试二进制与 redis_ 过滤器、单线程（与 verifier 要求一致）。
        self.assertIn("-p wxlike-server", text)
        self.assertIn("--features redis", text)
        self.assertIn("--test redis_discovery_redis", text)
        self.assertIn("-- redis_", text)
        self.assertIn("--test-threads=1", text)
        # fail-closed：缺 URL 直接退出；严格校验 executed>0 / failed=0 / cargo rc=0。
        self.assertIn("WXLIKE_TEST_REDIS_URL", text)
        self.assertIn("R_EXECUTED", text)
        self.assertIn("R_FAILED", text)
        self.assertIn("CARGO_RC", text)
        self.assertIn("REDIS-DISCOVERY-TESTS: OK", text)
        # 反作弊：代码行不得用 `|| true` 吞失败（注释里的“禁止 || true”说明不算）。
        code_lines = "\n".join(
            line for line in text.splitlines() if not line.lstrip().startswith("#")
        )
        self.assertNotIn("|| true", code_lines)

    def test_test_binary_is_feature_gated_with_redis_cases_and_no_ignore(self) -> None:
        self.assertTrue(self.test_bin_path.is_file(), "redis test binary missing")
        self.assertIn('#![cfg(feature = "redis")]', self.test_bin_text)
        self.assertRegex(self.test_bin_text, r"fn\s+redis_[A-Za-z0-9_]+\s*\(")
        # 行首属性才算 `#[ignore]`；`//!` doc 注释里的“不使用 #[ignore]”说明不算。
        self.assertIsNone(
            re.search(r"^\s*#\[ignore\]", self.test_bin_text, re.M),
            "redis 测试不得带 #[ignore]",
        )

    def test_fragment_has_no_continue_on_error(self) -> None:
        job = self._fragment_job()
        dumped = yaml.safe_dump(job, allow_unicode=True)
        self.assertNotIn("continue-on-error", dumped)

    def test_generated_workflow_carries_the_job(self) -> None:
        jobs = self.generated.get("jobs", {})
        self.assertIn(JOB_NAME, jobs, "compose 生成物必须包含 redis-integration")
        generated_job = jobs[JOB_NAME]
        dumped = yaml.safe_dump(generated_job, allow_unicode=True)
        self.assertIn("WXLIKE_TEST_REDIS_URL", dumped)
        self.assertIn(RUNNER, dumped)
        self.assertIn("redis:", dumped)
        self.assertIn("rust == 'true'", generated_job.get("if", ""))
        self.assertNotIn("full_tier", generated_job.get("if", ""))

    def test_required_checks_registers_the_job(self) -> None:
        self.assertIn(JOB_NAME, self.required.get("required", []))

    def test_gate_depends_on_the_job(self) -> None:
        gate_needs = self.audit.get("jobs", {}).get("gate", {}).get("needs", [])
        self.assertIn(JOB_NAME, gate_needs, "audit job 的 gate needs 必须包含 redis-integration")
        for name in self.required.get("required", []):
            if name != "gate":
                self.assertIn(name, gate_needs, f"gate 缺少 required job {name}")

    def test_gate_fallback_select_flags_are_synced(self) -> None:
        # gate.py 动态从 generated/ci.yml 提取标志；兜底表也必须同源（parity 测试强制）。
        self.assertIn(f'"{JOB_NAME}": ["rust"]', self.gate_py)

    def test_paths_rust_target_covers_server_tests(self) -> None:
        rust_targets = self.paths.get("targets", {}).get("rust", [])
        self.assertIn("server/**", rust_targets)


if __name__ == "__main__":
    unittest.main()
