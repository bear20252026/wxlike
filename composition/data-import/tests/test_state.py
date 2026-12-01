from __future__ import annotations

import json
import unittest
from pathlib import Path

from wximport.state import ImportState
from wximport.window import StopWriteWindow


class FakePsql:
    def __init__(self, responses: list[str] | None = None) -> None:
        self.responses = list(responses or [])
        self.calls: list[str] = []

    def run(self, sql: str, stdin_path=None) -> str:
        self.calls.append(sql)
        if self.responses:
            return self.responses.pop(0)
        return "ok" if "RETURNING" in sql else ""


def plan(tables=None):
    return type(
        "P",
        (),
        {
            "source_sha256": "abc",
            "source_data_version": 3,
            "source_path": Path("x.db"),
            "tables": tables or [],
        },
    )()


def table(source: str, target: str | None = None):
    return type("T", (), {"source": source, "target": target or source})()


def existing_run(**overrides):
    row = {
        "run_id": "run-1",
        "source_sha256": "abc",
        "started_at": 1,
        "status": "running",
        "lease_token": "other-lease",
        "lease_expires_at": 9_999_999_999_999,
    }
    row.update(overrides)
    return json.dumps(row)


class WindowTest(unittest.TestCase):
    def test_quiet_window(self) -> None:
        window = StopWriteWindow("abc", 7)
        window.record_table("items", 12)
        window.close("abc", 7)
        self.assertTrue(window.quiescent)
        self.assertGreaterEqual(window.duration_ms, 0)
        self.assertEqual(window.table_ms, {"items": 12})

    def test_changed_source_is_not_quiet(self) -> None:
        window = StopWriteWindow("abc", 7)
        window.close("def", 7)
        self.assertFalse(window.quiescent)
        self.assertFalse(window.to_dict()["quiescent"])


class StateTest(unittest.TestCase):
    def test_new_run_and_table_transitions(self) -> None:
        psql = FakePsql()
        state = ImportState(psql, "run-1", lease_token="lease-a")
        info = state.ensure_run(plan(), resume=False)
        self.assertEqual(info.status, "running")
        insert = next(call for call in psql.calls if "INSERT INTO import_run" in call)
        self.assertIn("lease_token", insert)
        self.assertIn("'lease-a'", insert)
        self.assertIn("ON CONFLICT (run_id) DO NOTHING", insert)
        state.finish("verified", True, 12, "ok")
        finish = psql.calls[-1]
        self.assertIn("status = 'verified'", finish)
        self.assertIn("quiescent = TRUE", finish)
        self.assertIn("lease_token = ''", finish)
        self.assertIn("lease_expires_at = 0", finish)

    def test_existing_run_requires_resume_and_same_hash(self) -> None:
        psql = FakePsql([existing_run(lease_token="lease-a")])
        state = ImportState(psql, "run-1", lease_token="lease-a")
        with self.assertRaises(RuntimeError):
            state.ensure_run(plan(), resume=False)
        psql.responses.append(existing_run(lease_token="lease-a"))
        info = state.ensure_run(plan(), resume=True)
        self.assertEqual(info.status, "running")

    def test_active_other_lease_is_rejected(self) -> None:
        state = ImportState(FakePsql([existing_run()]), "run-1", lease_token="lease-a")
        with self.assertRaisesRegex(RuntimeError, "owned by another importer"):
            state.ensure_run(plan(), resume=True)

    def test_expired_lease_can_be_taken_over(self) -> None:
        psql = FakePsql([existing_run(lease_expires_at=0)])
        state = ImportState(psql, "run-1", lease_token="lease-a")
        info = state.ensure_run(plan(), resume=True)
        self.assertEqual(info.status, "running")
        self.assertTrue(any("lease_token = 'lease-a'" in call for call in psql.calls))

    def test_insert_race_rechecks_source_and_lease(self) -> None:
        psql = FakePsql(["", "", existing_run(lease_expires_at=0), "ok"])
        state = ImportState(psql, "run-1", lease_token="lease-a")
        info = state.ensure_run(plan(), resume=True)
        self.assertEqual(info.status, "running")
        self.assertTrue(any("ON CONFLICT" in call for call in psql.calls))
        self.assertTrue(any("lease_token = 'lease-a'" in call for call in psql.calls))

    def test_register_marks_each_table_pending(self) -> None:
        psql = FakePsql(["[]"])
        state = ImportState(psql, "run-1", lease_token="lease-a")
        state.register(plan([table("a"), table("b")]))
        self.assertEqual(
            {key: row["status"] for key, row in state.rows.items()},
            {"a": "pending", "b": "pending"},
        )
        inserts = [call for call in psql.calls if "INSERT INTO import_table" in call]
        self.assertEqual(len(inserts), 2)
        self.assertTrue(all("lease_token = 'lease-a'" in call for call in inserts))

    def test_loaded_then_verified_stores_both_digests(self) -> None:
        psql = FakePsql()
        state = ImportState(psql, "run-1", lease_token="lease-a")
        state.rows["a"] = {
            "source_table": "a",
            "target_table": "a",
            "source_rows": -1,
            "loaded_rows": -1,
            "source_digest": "",
            "target_digest": "",
            "status": "pending",
            "started_at": 0,
            "finished_at": 0,
            "error": "",
        }
        state.loaded("a", 3, "src")
        state.verified("a", "dst")
        self.assertEqual(state.rows["a"]["loaded_rows"], 3)
        self.assertEqual(state.rows["a"]["source_digest"], "src")
        self.assertEqual(state.rows["a"]["target_digest"], "dst")
        self.assertEqual(state.rows["a"]["status"], "verified")
        self.assertTrue(any("source_digest = 'src'" in call for call in psql.calls))

    def test_update_without_lease_is_rejected(self) -> None:
        psql = FakePsql(["ok", ""])
        state = ImportState(psql, "run-1", lease_token="lease-a")
        state.rows["a"] = {
            "source_table": "a",
            "target_table": "a",
            "source_rows": -1,
            "loaded_rows": -1,
            "source_digest": "",
            "target_digest": "",
            "status": "pending",
            "started_at": 0,
            "finished_at": 0,
            "error": "",
        }
        with self.assertRaisesRegex(RuntimeError, "lease was lost"):
            state.loaded("a", 1, "d")


if __name__ == "__main__":
    unittest.main()
