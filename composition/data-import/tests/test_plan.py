from __future__ import annotations

import json
import sqlite3
import tempfile
import unittest
from pathlib import Path

from wximport.plan import (
    DERIVED_PROJECTION_TABLES,
    RUNTIME_STATE_TABLES,
    build_plan,
    dependency_order,
    plan_payload,
)
from wximport.snapshot import build_snapshot_database, parse_snapshot
from wximport.sqlite_source import source_table

ROOT = Path(__file__).resolve().parents[3]

# A1 精确 skipped 集合：10 张既有 DEFAULT_SKIP + call_session 运行期状态表。
EXPECTED_A1_SKIPPED = {
    "wallets",
    "ledger",
    "identity_session_token",
    "local_history_cursor",
    "local_history_message",
    "local_history_retention",
    "session_unread_flag",
    "session_local_delete",
    "identity_qr_create_counter",
    "identity_sms_resend_cooldown",
    "call_session",
}


class PlanTest(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.path = Path(self.temp.name) / "source.db"
        conn = sqlite3.connect(self.path)
        conn.executescript(
            """
            PRAGMA foreign_keys = ON;
            CREATE TABLE parent (id TEXT PRIMARY KEY, name TEXT NOT NULL);
            CREATE TABLE child (
                id TEXT PRIMARY KEY,
                parent_id TEXT NOT NULL REFERENCES parent(id),
                body TEXT
            );
            CREATE TABLE audit (id INTEGER PRIMARY KEY, note TEXT);
            CREATE TABLE identity_session_token (
                sid TEXT PRIMARY KEY,
                user_id TEXT NOT NULL,
                auth_level TEXT NOT NULL,
                features TEXT NOT NULL,
                serial INTEGER NOT NULL,
                issued_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL
            );
            """
        )
        conn.execute("INSERT INTO parent VALUES ('p1', 'P')")
        conn.execute("INSERT INTO child VALUES ('c1', 'p1', '')")
        conn.commit()
        conn.close()

    def tearDown(self) -> None:
        self.temp.cleanup()

    def test_parent_is_planned_before_child(self) -> None:
        plan = build_plan(self.path)
        names = [table.source for table in plan.tables]
        self.assertLess(names.index("parent"), names.index("child"))
        self.assertIn("audit", names)
        self.assertEqual(
            [name for name, _ in plan.skipped], ["identity_session_token"]
        )
        self.assertEqual(plan.tables[0].mode, "table")

    def test_mapping_can_skip_and_rename(self) -> None:
        mapping = Path(self.temp.name) / "map.json"
        mapping.write_text(
            json.dumps({"skip": {"audit": "derived elsewhere"}, "targets": {"child": "child_v2"}}),
            encoding="utf-8",
        )
        plan = build_plan(self.path, mapping)
        skipped = dict(plan.skipped)
        self.assertEqual(skipped.get("audit"), "derived elsewhere")
        self.assertIn("identity_session_token", skipped)
        child = next(table for table in plan.tables if table.source == "child")
        self.assertEqual(child.target, "child_v2")

    def test_identity_session_token_is_skipped_after_m017(self) -> None:
        plan = build_plan(self.path)
        skipped = dict(plan.skipped)
        self.assertIn("identity_session_token", skipped)
        self.assertIn("M017", skipped["identity_session_token"])
        self.assertNotIn(
            "identity_session_token", [table.source for table in plan.tables]
        )

    def test_two_source_tables_cannot_target_one_table(self) -> None:
        mapping = Path(self.temp.name) / "duplicate.json"
        mapping.write_text(
            json.dumps({"targets": {"audit": "parent"}}),
            encoding="utf-8",
        )
        with self.assertRaisesRegex(ValueError, "both target"):
            build_plan(self.path, mapping)

    def test_payload_contains_both_shapes(self) -> None:
        payload = plan_payload(build_plan(self.path))
        self.assertEqual(payload["source"]["sha256"], build_plan(self.path).source_sha256)
        child = next(table for table in payload["tables"] if table["source"] == "child")
        self.assertEqual([column["name"] for column in child["columns"]], ["id", "parent_id", "body"])


class DependencyOrderTest(unittest.TestCase):
    def test_cycle_is_broken_deterministically_with_a_warning(self) -> None:
        conn = sqlite3.connect(":memory:")
        conn.executescript(
            """
            CREATE TABLE a (id TEXT PRIMARY KEY, b_id TEXT REFERENCES b(id));
            CREATE TABLE b (id TEXT PRIMARY KEY, a_id TEXT REFERENCES a(id));
            """
        )
        tables = {"a": source_table(conn, "a"), "b": source_table(conn, "b")}
        first, warnings_a = dependency_order(tables)
        second, warnings_b = dependency_order(tables)
        conn.close()
        self.assertEqual(first, second)
        self.assertEqual(warnings_a, warnings_b)
        self.assertTrue(any("cycle" in warning for warning in warnings_a))
        self.assertEqual(sorted(first), ["a", "b"])


class A1ImportListTest(unittest.TestCase):
    """A1 裁决：call_session 显式剔除（运行期状态），group_mentions 保留导入。"""

    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.snapshot = ROOT / "crates" / "platform" / "tests" / "schema_snapshot.txt"
        self.sqlite_path = Path(self.temp.name) / "snapshot.sqlite"
        build_snapshot_database(self.snapshot, self.sqlite_path)
        self.plan = build_plan(self.sqlite_path)

    def tearDown(self) -> None:
        self.temp.cleanup()

    def test_call_session_is_explicit_runtime_skip_with_reason(self) -> None:
        skipped = dict(self.plan.skipped)
        self.assertIn("call_session", skipped)
        self.assertTrue(skipped["call_session"].strip())
        self.assertIn("runtime", skipped["call_session"].lower())
        self.assertNotIn("call_session", [table.source for table in self.plan.tables])
        # 结构化清单常量本身带理由，且与 build_plan 合并结果一致。
        self.assertIn("call_session", RUNTIME_STATE_TABLES)
        self.assertTrue(RUNTIME_STATE_TABLES["call_session"].strip())

    def test_group_mentions_stays_in_plan_under_a1(self) -> None:
        skipped = dict(self.plan.skipped)
        self.assertNotIn("group_mentions", skipped)
        self.assertIn("group_mentions", [table.source for table in self.plan.tables])
        # 派生清单只登记裁决理由，A1 下不合并进 skip。
        self.assertIn("group_mentions", DERIVED_PROJECTION_TABLES)
        self.assertTrue(DERIVED_PROJECTION_TABLES["group_mentions"].strip())

    def test_exact_skipped_set_and_final_count_107(self) -> None:
        skipped = {name for name, _ in self.plan.skipped}
        self.assertEqual(skipped, EXPECTED_A1_SKIPPED)
        self.assertEqual(len(self.plan.tables), 107)
        self.assertTrue(all(reason.strip() for _, reason in self.plan.skipped))

    def test_manifest_tables_still_exist_in_the_committed_snapshot(self) -> None:
        # 防过期豁免：清单里的表必须仍在 schema_snapshot.txt 中
        # （镜像 crates/platform/tests/pg_schema_parity.rs 的豁免存在性测试）。
        snapshot_tables = {
            table.name for table in parse_snapshot(self.snapshot.read_text(encoding="utf-8"))
        }
        for table in RUNTIME_STATE_TABLES:
            self.assertIn(table, snapshot_tables)
        for table in DERIVED_PROJECTION_TABLES:
            self.assertIn(table, snapshot_tables)


if __name__ == "__main__":
    unittest.main()
