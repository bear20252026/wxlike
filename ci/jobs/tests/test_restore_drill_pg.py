#!/usr/bin/env python3
"""Structural regression tests for ci/jobs/build/pg_restore_drill.sh.

The drill itself needs a live PostgreSQL 19.0, so these tests do not execute it.
They pin the assertion contract the shell script must keep:

* reproducible fixture seeding before the dump;
* source-vs-restored per-table row counts;
* key amount-sum comparisons;
* immutability probes that require a real SQLSTATE rejection (a successful
  UPDATE/DELETE is a failure; the probe must not be swallowed with ``|| true``);
* the existing M010-M024 assertion replay must remain in place;
* docker is only reachable through the external PG_DUMP_CONTAINER env hook.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DRILL = ROOT / "ci" / "jobs" / "build" / "pg_restore_drill.sh"


class PgRestoreDrillScriptTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.text = DRILL.read_text(encoding="utf-8")

    def test_script_exists_and_is_bash(self) -> None:
        self.assertTrue(DRILL.is_file())
        self.assertIn("#!/usr/bin/env bash", self.text)

    def test_seeds_reproducible_fixtures_before_dump(self) -> None:
        self.assertIn("seed_drill_fixtures", self.text)
        code_lines = [ln for ln in self.text.splitlines() if not ln.lstrip().startswith("#")]
        seed_call = next(i for i, ln in enumerate(code_lines) if ln.strip() == "seed_drill_fixtures")
        dump_cmd = next(
            i for i, ln in enumerate(code_lines) if ln.strip().startswith("DUMP_CMD=(pg_dump)")
        )
        self.assertLess(seed_call, dump_cmd, "fixtures must be seeded before pg_dump")
        for marker in (
            "wallets",
            "ledger",
            "identity_user",
            "identity_session_token",
            "media_object",
            "media_ref",
            "mailbox",
            "message_submit",
            "ledger_accounts",
            "ledger_journals",
            "ledger_entries",
            "ledger_closings",
            "import_run",
            "import_table",
        ):
            self.assertIn(marker, self.text)
        # Fixed IDs + conflict handling make consecutive runs idempotent.
        self.assertIn("ON CONFLICT", self.text)

    def test_row_count_comparison_source_vs_restored(self) -> None:
        self.assertIn("COMPARE_TABLES", self.text)
        self.assertIn("count(*)", self.text)
        self.assertIn("src_count", self.text)
        self.assertIn("dst_count", self.text)
        self.assertIn("FAIL row count mismatch", self.text)
        # Both connection URLs must be used.
        self.assertIn('"$DATABASE_URL"', self.text)
        self.assertIn('"$RESTORE_DATABASE_URL"', self.text)

    def test_amount_sum_comparison(self) -> None:
        self.assertIn("compare_sum", self.text)
        for label in (
            "wallets.balance",
            "legacy ledger.amount",
            "ledger_entries.amount_minor total",
            "ledger_entries debit side (positive)",
            "ledger_entries credit side (negative)",
            "wallet_balances view balance",
        ):
            self.assertIn(label, self.text)
        self.assertIn("sum(balance)", self.text)
        self.assertIn("sum(amount_minor)", self.text)

    def test_immutable_probes_require_sqlstate_and_fail_on_success(self) -> None:
        self.assertIn("assert_immutable_rejected", self.text)
        # RAISE EXCEPTION default SQLSTATE is P0001.
        self.assertIn("P0001", self.text)
        # A probe that succeeds must fail the drill, not be swallowed.
        self.assertIn("expected rejection", self.text)
        code_lines = [ln for ln in self.text.splitlines() if not ln.lstrip().startswith("#")]
        self.assertFalse(
            any("|| true" in ln for ln in code_lines),
            "immutability probe must not be swallowed with `|| true`",
        )
        for table in (
            "ledger_entries",
            "ledger_journals",
            "ledger_closings",
            "ledger_closing_balances",
        ):
            self.assertIn(table, self.text)
        # Both UPDATE and DELETE are probed on the immutable tables.
        self.assertIn("UPDATE ledger_entries", self.text)
        self.assertIn("DELETE FROM ledger_entries", self.text)
        self.assertIn("UPDATE ledger_journals", self.text)
        self.assertIn("DELETE FROM ledger_journals", self.text)

    def test_existing_assertion_replay_is_preserved(self) -> None:
        for filename in (
            "pg_migration_asserts.sql",
            "pg_migration_asserts_compat.sql",
            "pg_migration_asserts_content.sql",
            "pg_migration_asserts_identity_retry.sql",
            "pg_migration_asserts_identity_session_meta.sql",
            "pg_migration_asserts_identity_session_meta_table.sql",
            "pg_migration_asserts_identity_session_meta_cleanup.sql",
            "pg_migration_asserts_g03.sql",
            "pg_migration_asserts_import.sql",
            "pg_migration_asserts_import_compat.sql",
        ):
            self.assertIn(filename, self.text)

    def test_docker_only_via_pg_dump_container_env(self) -> None:
        # The only docker invocation must be the external PG_DUMP_CONTAINER hook.
        self.assertIn("PG_DUMP_CONTAINER", self.text)
        docker_lines = [ln for ln in self.text.splitlines() if "docker" in ln.lower()]
        self.assertTrue(docker_lines, "CI container dump hook must remain")
        for line in docker_lines:
            self.assertIn("PG_DUMP_CONTAINER", line)

    def test_restore_target_is_created_via_admin_database(self) -> None:
        self.assertIn("ADMIN_DATABASE_URL", self.text)
        self.assertIn("CREATE DATABASE", self.text)
        self.assertIn("DROP DATABASE IF EXISTS", self.text)
        self.assertIn("WITH (FORCE)", self.text)


if __name__ == "__main__":
    unittest.main()
