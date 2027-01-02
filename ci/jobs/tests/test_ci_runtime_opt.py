#!/usr/bin/env python3
"""CI 运行时优化批次（batch-ci-runtime）静态 + 纯函数测试。

覆盖两条优化线，全部离线可跑（不连 PG / 不编译 / 不调 GitHub）：

优化 4（test (ubuntu) 分片并行）：
* ``ci/jobs/build/shard_packages.py`` 纯函数轮转分片：任意 PACKAGES 列表下
  各 shard 并集 == 全部、交集为空、无漏无重，空分片返回空列表，非法参数报错；
* CLI 端到端（含空分片 exit 0、坏 JSON 非 0）；
* ``ci/jobs/build/job.yml`` 的 ``test`` job：matrix 增加 ``shard: [0,1]``、
  显示名带 shard、quick 腿调用分片脚本、full 档仅 shard 0 跑一次
  ``cargo test --workspace --locked``、其余 shard 腿显式 no-op；
* gate 对 matrix 腿显示名 ``test (os, shard N)`` 的域解析仍正确（模拟 NEEDS_JSON）。

优化 3（pg-integration / pg-migration 分层去重）：
* full 档 ``pg-migration`` 与 quick 档 ``pg-integration`` 共用
  ``scripts/pg_apply_migrations.sh``（单一事实源），迁移/断言不删不减；
* 脚本仍保留 M010-M024 + M026-M028 全部 DDL、幂等重跑、APPLY_ASSERTS=1
  与全部 pg_migration_asserts*.sql；
* ``pg_platform_tests.sh`` 的「0 选中 / 0 执行即失败」语义与真实 PG 守卫保留。
"""

from __future__ import annotations

import importlib.util
import json
import re
import subprocess
import sys
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"
BUILD = JOBS / "build"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


shard_packages = _load_module("shard_packages", BUILD / "shard_packages.py")
gate = _load_module("gate_runtime_opt", BUILD / "gate.py")


# ---------------------------------------------------------------------------
# 优化 4：分片纯函数
# ---------------------------------------------------------------------------


class ShardPackagesPureFunctionTest(unittest.TestCase):
    def test_round_robin_basic_two_shards(self) -> None:
        packages = [
            "crates/a/Cargo.toml",
            "server/Cargo.toml",
            "crates/b/Cargo.toml",
            "crates/c/Cargo.toml",
        ]
        self.assertEqual(
            shard_packages.shard_packages(packages, 0, 2),
            ["crates/a/Cargo.toml", "crates/b/Cargo.toml"],
        )
        self.assertEqual(
            shard_packages.shard_packages(packages, 1, 2),
            ["server/Cargo.toml", "crates/c/Cargo.toml"],
        )

    def test_coverage_union_and_disjoint_for_unique_packages(self) -> None:
        # 真实 PACKAGES 是 select_targets 去重后的唯一 manifest 路径列表；
        # 覆盖空列表、单包、奇数/偶数与 2/3/4 分片。
        cases = [
            [],
            ["crates/a/Cargo.toml"],
            ["crates/a/Cargo.toml", "server/Cargo.toml"],
            ["a", "b", "c"],
            ["a", "b", "c", "d", "e"],
            ["a", "b", "c", "d", "e", "f", "g"],
            [f"crates/p{i}/Cargo.toml" for i in range(13)],
        ]
        for packages in cases:
            for count in (2, 3, 4):
                with self.subTest(n=len(packages), count=count):
                    shards = [
                        shard_packages.shard_packages(packages, i, count)
                        for i in range(count)
                    ]
                    # 1) 并集 == 全部（无漏无重）。
                    self.assertEqual(
                        sorted(sum(shards, [])),
                        sorted(packages),
                        "分片并集必须恰好覆盖全部 PACKAGES",
                    )
                    # 2) 唯一 manifest 下两两交集为空。
                    for i in range(count):
                        for j in range(i + 1, count):
                            self.assertEqual(
                                set(shards[i]) & set(shards[j]),
                                set(),
                                f"shard {i} 与 shard {j} 不得有交集",
                            )
                    # 3) 总数守恒。
                    self.assertEqual(sum(len(s) for s in shards), len(packages))

    def test_multiset_conservation_even_with_duplicate_values(self) -> None:
        # 即使输入含重复值（纯函数按索引轮转），拼接后的多重集也必须守恒：
        # 每个输入位置恰好被分配一次，不丢不重。
        packages = ["x", "x", "y", "z", "z"]
        for count in (2, 3, 4):
            shards = [
                shard_packages.shard_packages(packages, i, count)
                for i in range(count)
            ]
            self.assertEqual(sorted(sum(shards, [])), sorted(packages))
            self.assertEqual(sum(len(s) for s in shards), len(packages))

    def test_empty_shard_returns_empty_list(self) -> None:
        # 1 个包分到 2 片：shard 1 为空，必须返回 [] 而不是报错。
        self.assertEqual(
            shard_packages.shard_packages(["crates/a/Cargo.toml"], 1, 2), []
        )
        self.assertEqual(shard_packages.shard_packages([], 0, 2), [])

    def test_order_preserved_within_shard(self) -> None:
        packages = [f"p{i}" for i in range(8)]
        for i in range(2):
            got = shard_packages.shard_packages(packages, i, 2)
            self.assertEqual(got, sorted(got, key=lambda p: packages.index(p)))

    def test_invalid_arguments_raise(self) -> None:
        with self.assertRaises(ValueError):
            shard_packages.shard_packages(["a"], 0, 0)
        with self.assertRaises(ValueError):
            shard_packages.shard_packages(["a"], 0, -1)
        with self.assertRaises(ValueError):
            shard_packages.shard_packages(["a"], -1, 2)
        with self.assertRaises(ValueError):
            shard_packages.shard_packages(["a"], 2, 2)


class ShardPackagesCliTest(unittest.TestCase):
    def _run_cli(self, packages_json: str, shard: int, count: int) -> subprocess.CompletedProcess:
        return subprocess.run(
            [
                sys.executable,
                str(BUILD / "shard_packages.py"),
                "--shard",
                str(shard),
                "--count",
                str(count),
            ],
            env={**__import__("os").environ, "PACKAGES": packages_json},
            capture_output=True,
            text=True,
        )

    def test_cli_emits_assigned_manifests_one_per_line(self) -> None:
        raw = json.dumps(["crates/a/Cargo.toml", "server/Cargo.toml", "crates/b/Cargo.toml"])
        r0 = self._run_cli(raw, 0, 2)
        self.assertEqual(r0.returncode, 0, r0.stderr)
        self.assertEqual(r0.stdout.splitlines(), ["crates/a/Cargo.toml", "crates/b/Cargo.toml"])
        r1 = self._run_cli(raw, 1, 2)
        self.assertEqual(r1.returncode, 0, r1.stderr)
        self.assertEqual(r1.stdout.splitlines(), ["server/Cargo.toml"])

    def test_cli_empty_shard_succeeds_with_no_output(self) -> None:
        r = self._run_cli(json.dumps(["crates/a/Cargo.toml"]), 1, 2)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "")

    def test_cli_bad_json_fails(self) -> None:
        r = self._run_cli("not-json", 0, 2)
        self.assertNotEqual(r.returncode, 0)


# ---------------------------------------------------------------------------
# 优化 4：test job workflow 接线（片段 + 合成产物）
# ---------------------------------------------------------------------------


class TestJobShardWiringTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.fragment = yaml.safe_load((BUILD / "job.yml").read_text(encoding="utf-8"))
        cls.generated = yaml.safe_load(
            (JOBS / "generated" / "ci.yml").read_text(encoding="utf-8")
        )
        cls.test_job = cls.fragment["jobs"]["test"]
        cls.generated_test = cls.generated["jobs"]["test"]

    def _steps_by_name(self, job: dict) -> dict[str, dict]:
        return {s.get("name", ""): s for s in job.get("steps", []) if s.get("name")}

    def test_matrix_adds_shard_dimension_and_name(self) -> None:
        matrix = self.test_job["strategy"]["matrix"]
        self.assertEqual(matrix["shard"], [0, 1])
        self.assertIn("fromJSON(needs.select.outputs.platforms)", matrix["os"])
        self.assertIn("shard", self.test_job["name"])
        # 合成产物必须同步（compose 重生成后）。
        self.assertEqual(
            self.generated_test["strategy"]["matrix"]["shard"], [0, 1]
        )

    def test_job_level_if_unchanged_rust_gate(self) -> None:
        self.assertEqual(
            self.test_job["if"], "needs.select.outputs.rust == 'true'"
        )

    def test_full_tier_runs_workspace_once_on_shard_zero(self) -> None:
        steps = self._steps_by_name(self.test_job)
        full = steps["cargo test (full workspace)"]
        self.assertIn("full_tier == 'true'", full["if"])
        self.assertIn("matrix.shard == 0", full["if"])
        self.assertEqual(full["run"].strip(), "cargo test --workspace --locked")
        # 整个 test job 内 workspace 全量命令只出现一次（shard 1 不重复全量）。
        workspace_runs = [
            s for s in self.test_job["steps"]
            if "cargo test --workspace --locked" in (s.get("run") or "")
        ]
        self.assertEqual(len(workspace_runs), 1)

    def test_full_tier_shard_one_has_explicit_noop(self) -> None:
        steps = self._steps_by_name(self.test_job)
        noop = steps["full tier shard no-op (workspace test runs on shard 0)"]
        self.assertIn("full_tier == 'true'", noop["if"])
        self.assertIn("matrix.shard != 0", noop["if"])
        self.assertIn("echo", noop["run"])

    def test_full_tier_shard_one_noop_runs_on_ubuntu_not_macos(self) -> None:
        # full 档 shard1 是 no-op，必须改落到 ubuntu-latest，避免 macOS/Windows
        # runner 容量排队取消拖红 gate；quick 档仍按 matrix.os 跑真实分片。
        runs_on = self.test_job["runs-on"]
        self.assertIn("full_tier == 'true'", runs_on)
        self.assertIn("matrix.shard == 1", runs_on)
        self.assertIn("ubuntu-latest", runs_on)
        self.assertIn("matrix.os", runs_on)
        self.assertEqual(self.generated_test["runs-on"], runs_on)

    def test_full_tier_shard_one_skips_heavy_setup(self) -> None:
        # full 档 shard1 腿只跑 no-op：checkout/toolchain/rust-cache 都必须带
        # 「quick 两片都跑，full 仅 shard0」门控，避免重复装工具链/恢复缓存。
        setup_ifs = []
        for step in self.test_job["steps"]:
            uses = step.get("uses") or ""
            if step.get("name") == "toolchain" or "actions/checkout" in uses or "rust-cache" in uses:
                setup_ifs.append(step.get("if", ""))
        self.assertEqual(len(setup_ifs), 3, "checkout/toolchain/rust-cache 三步都应被门控")
        for expr in setup_ifs:
            self.assertIn("full_tier != 'true'", expr)
            self.assertIn("matrix.shard == 0", expr)

    def test_quick_tier_uses_shard_script_and_empty_shard_succeeds(self) -> None:
        steps = self._steps_by_name(self.test_job)
        quick = next(
            s for name, s in steps.items() if name.startswith("cargo test (changed packages")
        )
        self.assertIn("full_tier != 'true'", quick["if"])
        env = quick.get("env", {})
        self.assertEqual(env["SHARD_INDEX"], "${{ matrix.shard }}")
        self.assertEqual(env["SHARD_COUNT"], "2")
        self.assertIn("PACKAGES", env)
        run = quick["run"]
        self.assertIn("ci/jobs/build/shard_packages.py", run)
        self.assertIn("--shard", run)
        self.assertIn("--count", run)
        # 空分片显式成功，不把空片当失败。
        self.assertIn('"${#manifests[@]}" -eq 0', run)
        self.assertIn("exit 0", run)
        # 仍逐包 cargo test（不跳测试）。
        self.assertIn("cargo test --locked --manifest-path", run)
        # 旧的串行 manifests.txt 循环已被分片脚本取代（仅针对 test job）。
        self.assertNotIn('> "$RUNNER_TEMP/manifests.txt"', run)

    def test_generated_ci_carries_sharded_test_job(self) -> None:
        dumped = yaml.safe_dump(self.generated_test, allow_unicode=True)
        self.assertIn("shard", dumped)
        self.assertIn("shard_packages.py", dumped)
        self.assertIn("cargo test --workspace --locked", dumped)


# ---------------------------------------------------------------------------
# 优化 3：pg-migration / pg-integration 单一事实源 + 断言不删
# ---------------------------------------------------------------------------


class PgMigrationDedupTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.fragment = yaml.safe_load((BUILD / "job.yml").read_text(encoding="utf-8"))
        cls.pg_migration = cls.fragment["jobs"]["pg-migration"]
        cls.pg_integration = yaml.safe_load(
            (JOBS / "pg-integration" / "job.yml").read_text(encoding="utf-8")
        )["jobs"]["pg-integration"]
        cls.apply_script = (ROOT / "scripts" / "pg_apply_migrations.sh").read_text(
            encoding="utf-8"
        )
        cls.platform_script = (BUILD / "pg_platform_tests.sh").read_text(
            encoding="utf-8"
        )

    def _job_combined_text(self, job: dict) -> str:
        parts = []
        for step in job.get("steps", []):
            parts.append(step.get("run", ""))
            for key, value in (step.get("env") or {}).items():
                parts.append(f"{key}={value}")
        return "\n".join(parts)

    def test_both_jobs_share_single_migration_script(self) -> None:
        mig_text = self._job_combined_text(self.pg_migration)
        integ_text = self._job_combined_text(self.pg_integration)
        for text, label in ((mig_text, "pg-migration"), (integ_text, "pg-integration")):
            self.assertIn("scripts/pg_apply_migrations.sh", text, label)
            # 合并文本把 step env 格式化为 KEY=value。
            self.assertIn("APPLY_ASSERTS=1", text, label)
            # M017 测试 fixture 仅 CI 显式 opt-in（默认不灌任意 DATABASE_URL）。
            self.assertIn("APPLY_FIXTURES=1", text, label)
        # 原始片段 YAML 必须显式把 APPLY_ASSERTS 置为 "1"（回放全部断言）。
        mig_raw = (BUILD / "job.yml").read_text(encoding="utf-8")
        integ_raw = (JOBS / "pg-integration" / "job.yml").read_text(encoding="utf-8")
        self.assertIn('APPLY_ASSERTS: "1"', mig_raw)
        self.assertIn('APPLY_ASSERTS: "1"', integ_raw)
        # 两个 CI job 都必须显式开启 fixture，保持归并前 CI 行为（M017 回填断言依赖它）。
        self.assertIn('APPLY_FIXTURES: "1"', mig_raw)
        self.assertIn('APPLY_FIXTURES: "1"', integ_raw)

    def test_pg_migration_no_longer_duplicates_inline_ddl(self) -> None:
        mig_text = self._job_combined_text(self.pg_migration)
        # 旧的内联 DDL 步骤已归并到共享脚本，不应再直接 psql 内联 M010 文件。
        self.assertNotIn("schema/proposals/G06/0001_ledger_commerce.sql", mig_text)
        self.assertNotIn("pg_migration_asserts.sql", mig_text)
        # 但 full 档独有下游演练步骤必须全部保留（不跳数据导入/恢复演练）。
        for retained in (
            "pg_data_import_census.sh",
            "pg_data_import_full_shape.sh",
            "pg_data_import_smoke.sh",
            "pg_import_smoke.sh",
            "pg_platform_tests.sh",
            "pg_restore_drill.sh",
        ):
            self.assertIn(retained, mig_text, f"pg-migration 必须保留 {retained}")

    def test_pg_migration_keeps_real_pg_service_and_full_tier_gate(self) -> None:
        self.assertIn("postgres:", str(self.pg_migration.get("services", {})))
        self.assertIn("full_tier == 'true'", self.pg_migration.get("if", ""))
        self.assertNotIn("continue-on-error", yaml.safe_dump(self.pg_migration))

    def test_apply_script_keeps_all_migrations_and_idempotent_rerun(self) -> None:
        script = self.apply_script
        self.assertIn("set -euo pipefail", script)
        self.assertIn("ON_ERROR_STOP=1", script)
        # M010-M039 迁移文件仍在路径中（不跳任何迁移，含补登的 M025/M029/M030）。
        # M012（G04/0002 media PG 兼容草案）已在 #683 退役，从脚本与本白名单同步移除；
        # 编号保留为墓碑（永不复用）。M033 Offline / M034 video / M035 mini / M036 catalog /
        # M037 history archive / M038 discovery / M039 message search 在本批次一并登记，
        # registry next_id=M040；media 元数据由基线 #716 根迁移 0003_media_native.sql 覆盖，
        # 不在此 proposals 轨道。
        migration_files = [
            "schema/proposals/G06/0001_ledger_commerce.sql",
            "schema/proposals/G02/0002_identity_pg_compat.sql",
            "schema/proposals/G06/0002_ledger_wallets_backfill.sql",
            "schema/proposals/G05/0003_content_pg_compat.sql",
            "schema/proposals/G02/0003_identity_retry.sql",
            "schema/proposals/G02/0004_identity_session_meta.sql",
            "ci/jobs/build/pg_m017_backfill_fixture.sql",
            "schema/proposals/G02/0005_identity_session_meta.sql",
            "schema/proposals/G02/0006_identity_session_meta_cleanup.sql",
            "schema/proposals/G03/0001_message_timeline.sql",
            "schema/proposals/G03/0002_message_delivery.sql",
            "schema/proposals/G02/0007_relations_acs.sql",
            "schema/proposals/G02/0008_identity_token_serial.sql",
            "schema/proposals/G02/0009_identity_job_open_unique.sql",
            "schema/proposals/G02/0010_identity_qr_create_counter_pg.sql",
            "schema/proposals/G02/0011_identity_sms_resend_cooldown_pg.sql",
            "schema/proposals/G02/0012_group_members_version_pg.sql",
            "schema/proposals/G03/0003_message_device_local.sql",
            "schema/proposals/G06/0003_commerce_pg_alignment.sql",
            "schema/proposals/G02/0013_security_device_keys_pg.sql",
            "schema/proposals/G03/0004_offline_message.sql",
            "schema/proposals/G10/0001_video_pg.sql",
            "schema/proposals/G08/0001_mini_pg.sql",
            "schema/proposals/G07/0001_catalog_orders.sql",
            "schema/proposals/G03/0004_history_archive_pg.sql",
            "schema/proposals/G07/0002_discovery_facts.sql",
            "schema/proposals/G03/0005_message_search_pg.sql",
            "schema/proposals/G00/0001_import_control.sql",
            "schema/proposals/G00/0002_import_compat_backfill.sql",
            "schema/proposals/G00/0003_import_run_lease.sql",
        ]
        for path in migration_files:
            self.assertIn(path, script, f"迁移文件不得从共享脚本消失: {path}")
        # 幂等重跑保留：M010 显式两次，循环迁移用 `for _ in 1 2`。
        self.assertEqual(script.count("schema/proposals/G06/0001_ledger_commerce.sql"), 2)
        self.assertIn("for _ in 1 2", script)
        self.assertIn("(1/2)", script)
        self.assertIn("(2/2)", script)

    def test_apply_script_keeps_all_asserts_and_apply_flag(self) -> None:
        script = self.apply_script
        self.assertIn('[[ "${APPLY_ASSERTS:-0}" == "1" ]]', script)
        assert_files = [
            "ci/jobs/build/pg_migration_asserts.sql",
            "ci/jobs/build/pg_migration_asserts_compat.sql",
            "ci/jobs/build/pg_migration_asserts_content.sql",
            "ci/jobs/build/pg_migration_asserts_identity_retry.sql",
            "ci/jobs/build/pg_migration_asserts_identity_session_meta.sql",
            "ci/jobs/build/pg_migration_asserts_identity_session_meta_table.sql",
            "ci/jobs/build/pg_migration_asserts_identity_session_meta_cleanup.sql",
            "ci/jobs/build/pg_migration_asserts_identity_job_open.sql",
            "ci/jobs/build/pg_migration_asserts_identity_qr_counter.sql",
            "ci/jobs/build/pg_migration_asserts_g03.sql",
            "ci/jobs/build/pg_m019_m022_behavior.sql",
            "ci/jobs/build/pg_migration_asserts_import.sql",
            "ci/jobs/build/pg_migration_asserts_import_compat.sql",
        ]
        for path in assert_files:
            self.assertIn(path, script, f"断言文件不得从共享脚本消失: {path}")

    def test_m017_fixture_is_ci_only_opt_in_and_defaults_off(self) -> None:
        script = self.apply_script
        # 默认关闭：只有显式 APPLY_FIXTURES=1 才回放测试种子（生产/演练默认路径不灌库）。
        self.assertIn('[[ "${APPLY_FIXTURES:-0}" == "1" ]]', script)
        # fixture 路径仍保留在脚本中（CI opt-in 时回放），但不得再有顶层无条件调用。
        self.assertIn("ci/jobs/build/pg_m017_backfill_fixture.sql", script)
        self.assertIsNone(
            re.search(r"^psql_run\b.*pg_m017_backfill_fixture\.sql", script, re.M),
            "fixture 不得在顶层无条件执行（默认/生产路径禁止向任意 DATABASE_URL 灌假数据）",
        )
        # 守卫块内的调用必须缩进在 if 体中。
        self.assertRegex(
            script, r"(?m)^\s+psql_run\b.*pg_m017_backfill_fixture\.sql",
            "fixture 调用必须位于 APPLY_FIXTURES 守卫块内",
        )
        # M025（import_run 租约）必须在 M023/M024 之后被应用，且保留首次+重跑。
        self.assertIn("schema/proposals/G00/0003_import_run_lease.sql", script)
        self.assertGreaterEqual(
            script.count("schema/proposals/G00/0003_import_run_lease.sql"), 1
        )

    def test_platform_tests_keep_zero_test_failure_semantics(self) -> None:
        script = self.platform_script
        self.assertIn("set -euo pipefail", script)
        self.assertIn(": \"${WXLIKE_TEST_PG_URL:", script)
        self.assertIn("--test-threads=1", script)
        # 三段（platform / server / message）都必须保留「0 选中」与「0 执行」失败。
        self.assertGreaterEqual(script.count("-eq 0"), 6)
        self.assertIn("0 selected", script)
        self.assertIn("0 tests executed", script)
        self.assertIn("exit 1", script)
        # 真实 PG 测试族仍在（不得降级为 skip 即成功）。
        self.assertIn("postgres_", script)
        self.assertIn("PG-PLATFORM-TESTS: OK", script)
        self.assertIn("PG-SERVER-TESTS: OK", script)
        self.assertIn("PG-MESSAGE-TESTS: OK", script)


# ---------------------------------------------------------------------------
# 优化 4：gate 对 matrix 腿显示名的域解析（模拟 NEEDS_JSON）
# ---------------------------------------------------------------------------


class GateMatrixDisplayNameTest(unittest.TestCase):
    def test_domain_parse_strips_matrix_suffix(self) -> None:
        for display in (
            "test (ubuntu-latest, 0)",
            "test (ubuntu-latest, 1)",
            "test (windows-latest, 0)",
            "test (macos-latest, 1)",
        ):
            domain = display.split(" ")[0].split("(")[0].strip()
            self.assertEqual(domain, "test")

    def test_select_skips_job_handles_matrix_display_names(self) -> None:
        # rust=false：test 域被路径选路跳过（绿）。
        self.assertTrue(
            gate.select_skips_job("test (ubuntu-latest, 0)", {"rust": "false"})
        )
        # rust=true：test 本应运行，跳过即未解释（红）。
        self.assertFalse(
            gate.select_skips_job("test (ubuntu-latest, 1)", {"rust": "true"})
        )

    def test_gate_subprocess_needs_json_aggregate(self) -> None:
        required = json.loads(
            (JOBS / "policy" / "required-checks.json").read_text(encoding="utf-8")
        )["required"]

        def needs(results: dict[str, str]) -> dict:
            return {
                name: {"result": results.get(name, "success")}
                for name in required
                if name != "gate"
            }

        # 全 success + rust=true → gate 绿（matrix 腿在 needs 里聚合为 "test"）。
        env = {
            **__import__("os").environ,
            "NEEDS_JSON": json.dumps(needs({"test": "success"})),
            "SELECT_JSON": json.dumps({"rust": "true", "full_tier": "false"}),
        }
        env.pop("GITHUB_STEP_SUMMARY", None)
        ok = subprocess.run(
            [sys.executable, str(BUILD / "gate.py")],
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)

        # quick 档 rust=false：test 聚合 skipped 属合法路径跳过 → 绿。
        env_skip = {
            **__import__("os").environ,
            "NEEDS_JSON": json.dumps(needs({"test": "skipped"})),
            "SELECT_JSON": json.dumps({"rust": "false", "full_tier": "false"}),
        }
        env_skip.pop("GITHUB_STEP_SUMMARY", None)
        skipped = subprocess.run(
            [sys.executable, str(BUILD / "gate.py")],
            env=env_skip,
            capture_output=True,
            text=True,
        )
        self.assertEqual(skipped.returncode, 0, skipped.stderr)

        # rust=true 但 test 聚合 skipped（runner 取消/依赖失败）→ 必须红，不被放宽。
        env_bad = {
            **__import__("os").environ,
            "NEEDS_JSON": json.dumps(needs({"test": "skipped"})),
            "SELECT_JSON": json.dumps({"rust": "true", "full_tier": "false"}),
        }
        env_bad.pop("GITHUB_STEP_SUMMARY", None)
        bad = subprocess.run(
            [sys.executable, str(BUILD / "gate.py")],
            env=env_bad,
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("unexplained skips", bad.stderr)


if __name__ == "__main__":
    unittest.main()
