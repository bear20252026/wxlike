#!/usr/bin/env bash
# G00-04 S4 full-shape import: run the real resumable importer over the empty
# schema snapshot (full SQLite catalog inventory, currently 119 tables). Zero-row
# COPY still exercises every planned target's DELETE, COPY/INSERT, read-back and
# sequence-reset path, including the compatibility views and PostgreSQL-only
# foreign keys. The planned count (107 under A1) and the exact skipped set are
# asserted offline before the import; the SQL block below asserts the imported
# row count matches the plan.
set -euo pipefail

: "${DATABASE_URL:?DATABASE_URL is required}"
export WXLIKE_PG_URL="$DATABASE_URL"
SQLITE_FILE="$(mktemp /tmp/wxlike-shape-XXXXXX.db)"
WORK_DIR="$(mktemp -d /tmp/wxlike-shape-work-XXXXXX)"
trap 'rm -f "$SQLITE_FILE"; rm -rf "$WORK_DIR"' EXIT

PYTHONPATH=composition/data-import python3 - "$SQLITE_FILE" <<'PY'
import sys
from pathlib import Path

from wximport.plan import build_plan
from wximport.snapshot import build_snapshot_database

snapshot = Path("crates/platform/tests/schema_snapshot.txt")
tables = build_snapshot_database(snapshot, Path(sys.argv[1]))
print(f"shape source: {len(tables)} tables")

# A1 离线复算：119 快照表 - 1 引擎账本 - 10 既有 skip - 1 运行期表 = 107。
plan = build_plan(Path(sys.argv[1]))
expected_skipped = {
    "wallets", "ledger", "identity_session_token",
    "local_history_cursor", "local_history_message", "local_history_retention",
    "session_unread_flag", "session_local_delete", "identity_qr_create_counter",
    "identity_sms_resend_cooldown",
    "call_session",
}
skipped = {name for name, _ in plan.skipped}
assert skipped == expected_skipped, (
    "skipped set drift: extra=%r missing=%r"
    % (sorted(skipped - expected_skipped), sorted(expected_skipped - skipped))
)
assert all(reason.strip() for _, reason in plan.skipped), "every skip needs a reason"
assert len(plan.tables) == 107, len(plan.tables)
assert "group_mentions" in [t.source for t in plan.tables], "A1 keeps group_mentions"
print(f"shape plan: {len(plan.tables)} planned tables, {len(skipped)} exact skips")
PY

psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -c "DELETE FROM import_run WHERE run_id = 'ci-shape'"

PYTHONPATH=composition/data-import python3 composition/data-import/preflight.py \
  --sqlite "$SQLITE_FILE" \
  --output "$WORK_DIR/preflight.json"

python3 composition/data-import/import_all.py \
  --sqlite "$SQLITE_FILE" \
  --work-dir "$WORK_DIR" \
  --run-id ci-shape \
  --max-window-seconds 300

psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -q <<'SQL'
DO $$
DECLARE
    actual integer;
BEGIN
    SELECT count(*) INTO actual FROM import_table WHERE run_id = 'ci-shape';
    IF actual <> 107 THEN
        RAISE EXCEPTION 'full-shape: expected 107 planned tables, got %', actual;
    END IF;
    IF EXISTS (
        SELECT 1 FROM import_table WHERE run_id = 'ci-shape' AND status <> 'verified'
    ) THEN
        RAISE EXCEPTION 'full-shape: not every table verified';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM import_run WHERE run_id = 'ci-shape' AND status = 'verified'
    ) THEN
        RAISE EXCEPTION 'full-shape: run not verified';
    END IF;
END $$;
SQL
