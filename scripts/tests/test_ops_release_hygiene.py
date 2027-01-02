#!/usr/bin/env python3
"""#656 运维与发布隐患子包的离线静态单测。

零 cargo / 零 docker / 零网络，覆盖三件事：

1. ``scripts/pg_apply_root_migrations.sh`` 的 M017 测试 fixture 必须是 CI 专用
   显式 opt-in（``APPLY_FIXTURES=1``），默认/生产路径绝不向任意 DATABASE_URL
   灌测试假数据；折叠进根迁移的 M025/M027-M040 文件必须真实落盘且幂等。
2. ``schema/registry/migrations.json`` 必须登记 M027-M040（M025 已在），
   ``next_id`` 前进到 M041，且每个 module 文件真实存在。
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

PG_SCRIPT = ROOT / "scripts" / "pg_apply_root_migrations.sh"
MIGRATIONS_JSON = ROOT / "schema" / "registry" / "migrations.json"
ROOT_DOCKERFILE = ROOT / "Dockerfile"
SERVER_DOCKERFILE = ROOT / "containers" / "server" / "Dockerfile"
BUILD_JOB = ROOT / "ci" / "jobs" / "build" / "job.yml"
PG_INTEGRATION_JOB = ROOT / "ci" / "jobs" / "pg-integration" / "job.yml"

TRIXIE_DIGEST = "debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0"
RUST_BUILD_IMAGE = "rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97"

# 折叠进根迁移的编号（编号 -> 相对仓库根的根迁移 SQL 文件）。
REQUIRED_MIGRATIONS = {
    "M025": "migrations/0039_import_run_lease.sql",
    "M027": "migrations/0023_identity_qr_create_counter.sql",
    "M028": "migrations/0024_identity_sms_resend_cooldown.sql",
    "M029": "migrations/0025_group_members_version.sql",
    "M030": "migrations/0026_message_device_local.sql",
    "M031": "migrations/0027_commerce_pg_alignment.sql",
    "M032": "migrations/0028_security_device_keys.sql",
    "M033": "migrations/0029_offline_message.sql",
    "M034": "migrations/0030_video_pg.sql",
    "M035": "migrations/0031_mini_control_plane.sql",
    "M036": "migrations/0032_catalog_orders.sql",
    "M037": "migrations/0033_history_archive.sql",
    "M038": "migrations/0034_discovery_facts.sql",
    "M039": "migrations/0035_message_search.sql",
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

    def test_required_migrations_files_exist(self) -> None:
        # 根迁移由执行器 glob 应用；登记的折叠迁移文件必须真实落盘。
        for mid, rel_path in REQUIRED_MIGRATIONS.items():
            self.assertTrue((ROOT / rel_path).is_file(), f"{mid} 迁移文件缺失: {rel_path}")

    def test_runner_globs_root_migrations_and_not_proposals(self) -> None:
        # 执行器只认根 migrations/ 目录；可执行语句不得再回指 schema/proposals 草稿轨道
        # （注释里的历史沿革说明不算引用）。
        self.assertIn('MIGRATIONS_DIR="${REPO_ROOT}/migrations"', self.script)
        code_lines = [
            line.split("#", 1)[0] for line in self.script.splitlines()
        ]
        code_body = "\n".join(code_lines)
        self.assertNotIn("schema/proposals/", code_body)
        migration_files = sorted((ROOT / "migrations").glob("*.sql"))
        self.assertGreaterEqual(len(migration_files), 30)

    def test_m025_applied_after_m023_m024(self) -> None:
        # M025（import_run 租约）依赖 M023/M024，根迁移编号序 0037 < 0038 < 0039。
        ordered = sorted(p.name for p in (ROOT / "migrations").glob("003[789]_*.sql"))
        self.assertEqual(
            ordered,
            [
                "0037_import_control.sql",
                "0038_import_compat_backfill.sql",
                "0039_import_run_lease.sql",
            ],
        )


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
        for mid in (
            "M025", "M027", "M028", "M029", "M030", "M031", "M032",
            "M033", "M034", "M035", "M036", "M037", "M038", "M039", "M040",
        ):
            self.assertIn(mid, ids)
        # 折叠后 M001-M040 连续登记，next_id 前进到 M041。
        self.assertEqual(self.data["next_id"], "M041")

    def test_registered_modules_exist_and_fields_complete(self) -> None:
        for entry in self.data["migrations"]:
            for key in ("id", "name", "module", "description", "introduced"):
                self.assertTrue(str(entry.get(key, "")).strip(), f"{entry.get('id')} 缺字段 {key}")
            module = entry["module"]
            # M001-M009 的 module 是 Rust 内嵌 SCHEMA/迁移函数的描述串，不是文件路径；
            # 仅对 schema/ 与 migrations/ 前缀的真实 SQL 模块做文件存在性校验。
            if module.startswith(("schema/", "migrations/")):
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
            self.assertIn("scripts/pg_apply_root_migrations.sh", text, f"{job_path} 必须调用共享脚本")
            self.assertIn('APPLY_FIXTURES: "1"', text, f"{job_path} 必须显式开启 CI fixture")
            self.assertIn('APPLY_ASSERTS: "1"', text, f"{job_path} 必须显式开启迁移断言")


class SearchBackendSplitStaticTest(unittest.TestCase):
    """#684 3B-3g：消息搜索 PG 原生闭环 + SQLite/Tantivy 兼容路径静态不回归。

    本守卫零 cargo/零 PG，只钉住组合根后端分裂、handler 走端口、PG 仓储原生查询，
    以及新增 env-gated 测试的反作弊形状（缺 URL 早退、无 #[ignore]、覆盖契约场景）。
    真实 PG 行为由 pg-integration job 的 postgres_ 测试验证。
    """

    @classmethod
    def setUpClass(cls) -> None:
        cls.stack = (ROOT / "server/src/stack/mod.rs").read_text(encoding="utf-8")
        cls.search_port = (ROOT / "server/src/history/search_port.rs").read_text(encoding="utf-8")
        cls.core = (ROOT / "server/src/history/handlers/core.rs").read_text(encoding="utf-8")
        cls.env = (ROOT / "server/src/env.rs").read_text(encoding="utf-8")
        cls.pg_archive = (
            ROOT / "crates/message/src/pg_history_archive.rs"
        ).read_text(encoding="utf-8")
        cls.msg_test = (
            ROOT / "crates/message/tests/postgres_message_search.rs"
        ).read_text(encoding="utf-8")
        cls.srv_test = (
            ROOT / "server/tests/postgres_message_search.rs"
        ).read_text(encoding="utf-8")

    def test_composition_root_selects_search_by_backend(self) -> None:
        # SQLite 臂：仍由 build_search 建节点本地 Tantivy 并包成 TantivyMessageSearch。
        # rustfmt 可能把实参换行，用 \s* 容忍空白/换行，钉住「Tantivy 包 build_search」装配关系。
        self.assertRegex(
            self.stack,
            r"TantivyMessageSearch::new\(\s*build_search\(",
            "SQLite 模式必须保留 Tantivy+Store 搜索兼容路径（零回归）",
        )
        # PG 臂：走 M039 归档投影，不建本地 Tantivy。
        self.assertIn(
            "PgArchiveMessageSearch::new(pg)",
            self.stack,
            "PG 模式必须装配 PgArchiveMessageSearch（M039 原生 ILIKE 投影）",
        )
        self.assertIn("Arc<dyn MessageSearchPort>", self.stack)

    def test_handler_uses_backend_neutral_search_port(self) -> None:
        self.assertIn(
            "search_candidates(needle, &convs, limit)",
            self.core,
            "search_messages handler 必须经 MessageSearchPort 取候选",
        )
        self.assertNotIn(
            ".search(needle, &convs, limit)",
            self.core,
            "handler 不得再直接调用 Tantivy SearchIndex::search（PG 模式无本地索引）",
        )

    def test_search_port_defines_both_backends(self) -> None:
        self.assertIn("pub trait MessageSearchPort", self.search_port)
        self.assertIn("struct TantivyMessageSearch", self.search_port)
        self.assertIn("struct PgArchiveMessageSearch", self.search_port)
        self.assertIn("impl MessageSearchPort for TantivyMessageSearch", self.search_port)
        self.assertIn("impl MessageSearchPort for PgArchiveMessageSearch", self.search_port)

    def test_pg_repository_uses_native_archive_projection(self) -> None:
        self.assertIn("pub async fn search_messages", self.pg_archive)
        self.assertIn("search_text ILIKE", self.pg_archive)
        self.assertIn("ESCAPE", self.pg_archive)
        self.assertIn("escape_like_pattern", self.pg_archive)
        # 撤回行在 SQL 层排除，且投影列在撤回时清空。
        self.assertIn("withdrawn = FALSE", self.pg_archive)
        self.assertIn("search_text = ''", self.pg_archive)

    def test_sqlite_tantivy_path_remains_in_env(self) -> None:
        self.assertIn("pub(crate) fn build_search", self.env)
        self.assertIn("struct SearchIndexer", self.env)
        self.assertIn("SQLite 消息后端使用", self.env)

    def test_pg_search_tests_are_env_gated_without_ignore(self) -> None:
        for label, text in (("message", self.msg_test), ("server", self.srv_test)):
            self.assertIn("WXLIKE_TEST_PG_URL", text, f"{label} 测试必须 env-gated")
            self.assertIn("return;", text, f"{label} 测试缺 URL 时必须 early-return")
            self.assertNotIn("#[ignore]", text, f"{label} 测试禁止 #[ignore]（缺 URL 早退而非忽略）")
            self.assertRegex(
                text,
                r"async fn postgres_[A-Za-z0-9_]+\s*\(",
                f"{label} 测试必须有 postgres_ 前缀函数（CI 自动发现）",
            )

    def test_pg_search_tests_cover_required_contract(self) -> None:
        required_msg = [
            "matches_case_insensitive_and_chinese",
            "respects_limit",
            "excludes_withdrawn",
            "enforces_visible_conversations",
            "escapes_like_wildcards",
            "cross_instance_visibility",
        ]
        for name in required_msg:
            self.assertIn(name, self.msg_test, f"message PG 搜索测试缺契约场景: {name}")
        self.assertIn("cross_instance_candidate_and_archive_adjudication", self.srv_test)
        self.assertIn("filters_limit_chinese_and_escapes", self.srv_test)


if __name__ == "__main__":
    unittest.main()
