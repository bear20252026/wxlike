#!/usr/bin/env python3
"""#656 运维与发布隐患子包的离线静态单测。

零 cargo / 零 docker / 零网络，覆盖三件事：

1. ``scripts/pg_apply_migrations.sh`` 的 M017 测试 fixture 必须是 CI 专用
   显式 opt-in（``APPLY_FIXTURES=1``），默认/生产路径绝不向任意 DATABASE_URL
   灌测试假数据；同时 M025 与 M027-M032 必须在脚本中被应用且幂等。
2. ``schema/registry/migrations.json`` 必须登记 M027-M032（M025 已在），
   ``next_id`` 前进到 M033，且每个 module 文件真实存在。
3. 根 ``Dockerfile`` 运行时阶段与 ``containers/server/Dockerfile`` 对齐
   （trixie 同 digest、sqlite3+tini、--only-upgrade 定向补丁、STOPSIGNAL/
   tini ENTRYPOINT、10001 非 root、/health 探针），同时保留根镜像自己的
   构建阶段结构（WORKDIR /wxlike + 普通 cargo build + 从 target 拷贝）。

另校验两个 CI job 片段在调用脚本时显式 ``APPLY_FIXTURES: "1"``，保持 CI 行为。

运行：
    python3 -m unittest scripts.tests.test_ops_release_hygiene -v
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

PG_SCRIPT = ROOT / "scripts" / "pg_apply_migrations.sh"
MIGRATIONS_JSON = ROOT / "schema" / "registry" / "migrations.json"
ROOT_DOCKERFILE = ROOT / "Dockerfile"
SERVER_DOCKERFILE = ROOT / "containers" / "server" / "Dockerfile"
BUILD_JOB = ROOT / "ci" / "jobs" / "build" / "job.yml"
PG_INTEGRATION_JOB = ROOT / "ci" / "jobs" / "pg-integration" / "job.yml"

TRIXIE_DIGEST = "debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0"
RUST_BUILD_IMAGE = "rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97"

# 脚本必须应用的迁移（编号 -> 相对仓库根的 SQL 文件）。
REQUIRED_MIGRATIONS = {
    "M025": "schema/proposals/G00/0003_import_run_lease.sql",
    "M027": "schema/proposals/G02/0010_identity_qr_create_counter_pg.sql",
    "M028": "schema/proposals/G02/0011_identity_sms_resend_cooldown_pg.sql",
    "M029": "schema/proposals/G02/0012_group_members_version_pg.sql",
    "M030": "schema/proposals/G03/0003_message_device_local.sql",
    "M031": "schema/proposals/G06/0003_commerce_pg_alignment.sql",
    "M032": "schema/proposals/G02/0013_security_device_keys_pg.sql",
}


class PgApplyMigrationsScriptTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.script = PG_SCRIPT.read_text(encoding="utf-8")

    def test_fixture_is_ci_only_opt_in_and_defaults_off(self) -> None:
        # 默认关闭：守卫默认值为 0，只有显式 APPLY_FIXTURES=1 才执行。
        self.assertIn('[[ "${APPLY_FIXTURES:-0}" == "1" ]]', self.script)
        # fixture 路径仍保留（CI opt-in 时回放）。
        self.assertIn("ci/jobs/build/pg_m017_backfill_fixture.sql", self.script)
        # 不得再有顶层（未缩进）无条件 psql_run 灌 fixture。
        self.assertIsNone(
            re.search(r"^psql_run\b.*pg_m017_backfill_fixture\.sql", self.script, re.M),
            "fixture 禁止在顶层无条件执行（默认/生产路径不得灌测试假数据）",
        )
        # 守卫块内的调用必须缩进在 if 体中。
        self.assertRegex(
            self.script,
            r"(?m)^\s+psql_run\b.*pg_m017_backfill_fixture\.sql",
            "fixture 调用必须位于 APPLY_FIXTURES 守卫块内",
        )

    def test_asserts_opt_in_remains(self) -> None:
        # 既有 APPLY_ASSERTS 开关与断言回放不得被削弱。
        self.assertIn('[[ "${APPLY_ASSERTS:-0}" == "1" ]]', self.script)
        self.assertIn("pg_migration_asserts", self.script)

    def test_required_migrations_applied_and_files_exist(self) -> None:
        for mid, rel_path in REQUIRED_MIGRATIONS.items():
            self.assertIn(rel_path, self.script, f"{mid} 必须在脚本中应用: {rel_path}")
            self.assertTrue((ROOT / rel_path).is_file(), f"{mid} 迁移文件缺失: {rel_path}")

    def test_every_referenced_schema_sql_exists(self) -> None:
        # 脚本 -f 引用的所有 schema/proposals/*.sql 都必须真实存在（防编号/路径漂移）。
        referenced = re.findall(r"-f\s+(schema/proposals/\S+\.sql)", self.script)
        self.assertTrue(referenced, "脚本应至少引用一个 schema 迁移文件")
        for rel_path in referenced:
            self.assertTrue((ROOT / rel_path).is_file(), f"脚本引用了不存在的迁移: {rel_path}")

    def test_m025_applied_after_m023_m024(self) -> None:
        # M025 依赖 M023 建出的 import_run，必须排在 M023/M024 之后。
        pos_m023 = self.script.find("G00/0001_import_control.sql")
        pos_m024 = self.script.find("G00/0002_import_compat_backfill.sql")
        pos_m025 = self.script.find("G00/0003_import_run_lease.sql")
        self.assertGreater(pos_m023, 0)
        self.assertGreater(pos_m024, pos_m023)
        self.assertGreater(pos_m025, pos_m024)


class MigrationsRegistryTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.data = json.loads(MIGRATIONS_JSON.read_text(encoding="utf-8"))

    def test_registry_shape_and_next_id(self) -> None:
        self.assertEqual(self.data.get("contract_version"), "migrations-registry-v1")
        migrations = self.data["migrations"]
        self.assertIsInstance(migrations, list)
        ids = [m["id"] for m in migrations]
        self.assertEqual(len(ids), len(set(ids)), "迁移 id 不得重复")
        for mid in ("M025", "M027", "M028", "M029", "M030", "M031", "M032"):
            self.assertIn(mid, ids)
        # M027-M032 已补登记，next_id 前进到 M033。
        self.assertEqual(self.data["next_id"], "M033")

    def test_registered_modules_exist_and_fields_complete(self) -> None:
        for entry in self.data["migrations"]:
            for key in ("id", "name", "module", "description", "introduced"):
                self.assertTrue(str(entry.get(key, "")).strip(), f"{entry.get('id')} 缺字段 {key}")
            module = entry["module"]
            # M001-M009 的 module 是 Rust 内嵌 SCHEMA/迁移函数的描述串，不是文件路径；
            # 仅对 schema/ 前缀的真实 SQL 模块做文件存在性校验。
            if module.startswith("schema/"):
                self.assertTrue(
                    (ROOT / module).is_file(),
                    f"{entry['id']} 登记的 module 文件不存在: {module}",
                )

    def test_m027_to_m031_modules_match_script(self) -> None:
        by_id = {m["id"]: m["module"] for m in self.data["migrations"]}
        for mid, rel_path in REQUIRED_MIGRATIONS.items():
            self.assertEqual(by_id[mid], rel_path, f"{mid} 登记路径与脚本不一致")


class RootDockerfileAlignmentTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.root = ROOT_DOCKERFILE.read_text(encoding="utf-8")
        cls.server = SERVER_DOCKERFILE.read_text(encoding="utf-8")

    def _from_lines(self, text: str) -> list[str]:
        return re.findall(r"^FROM\s+(\S+)", text, re.M)

    def test_runtime_base_matches_release_image(self) -> None:
        root_from = self._from_lines(self.root)
        server_from = self._from_lines(self.server)
        self.assertGreaterEqual(len(root_from), 2, "根 Dockerfile 应有 build + runtime 两个 FROM")
        # 最后一个 FROM 是运行阶段。
        self.assertEqual(root_from[-1], TRIXIE_DIGEST)
        self.assertEqual(server_from[-1], TRIXIE_DIGEST, "release 镜像 digest 应与根镜像一致")
        self.assertNotIn("bookworm-slim", root_from[-1], "运行阶段不得再用 bookworm-slim")

    def test_runtime_security_invariants_aligned(self) -> None:
        for token in (
            "sqlite3",
            "tini",
            "--only-upgrade",
            "libc6 libc-bin libzstd1 login.defs passwd",
            "STOPSIGNAL SIGTERM",
            'ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/wxlike-server"]',
            "USER 10001:10001",
            'CMD ["curl", "-fsS", "http://127.0.0.1:8099/health"]',
            "EXPOSE 8099 9443/udp",
        ):
            self.assertIn(token, self.root, f"根 Dockerfile 缺少对齐项: {token}")
        # 旧的裸 CMD 与 tini ENTRYPOINT 会重复传参，必须移除。
        self.assertNotRegex(self.root, r'^CMD\s+\["wxlike-server"\]\s*$', "不得保留与 ENTRYPOINT 重复的裸 CMD")

    def test_root_build_stage_structure_preserved(self) -> None:
        # 根镜像自己的构建结构（不引入 BuildKit cache mount / /src 布局）保持不变。
        self.assertIn(RUST_BUILD_IMAGE, self.root)
        self.assertIn("WORKDIR /wxlike", self.root)
        self.assertIn(
            "cargo build --locked --release -p wxlike-server --features redis", self.root
        )
        self.assertIn(
            "COPY --from=build /wxlike/target/release/wxlike-server /usr/local/bin/wxlike-server",
            self.root,
        )

    def test_runtime_user_and_healthcheck_match_server(self) -> None:
        # 与 release 镜像一致的非 root uid/gid 与 /health 探针。
        self.assertIn("--gid 10001 wxlike", self.root)
        self.assertIn("--uid 10001 --gid 10001", self.root)
        self.assertIn("/health", self.root)


class CiCallSiteOptInTest(unittest.TestCase):
    def test_both_pg_jobs_opt_in_fixtures_and_asserts(self) -> None:
        for job_path in (BUILD_JOB, PG_INTEGRATION_JOB):
            text = job_path.read_text(encoding="utf-8")
            self.assertIn("scripts/pg_apply_migrations.sh", text, f"{job_path} 必须调用共享脚本")
            self.assertIn('APPLY_FIXTURES: "1"', text, f"{job_path} 必须显式开启 CI fixture")
            self.assertIn('APPLY_ASSERTS: "1"', text, f"{job_path} 必须显式开启迁移断言")


if __name__ == "__main__":
    unittest.main()
