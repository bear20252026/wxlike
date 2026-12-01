-- M025 — import_run ownership lease (M-29)
--
-- M023's importer used check-then-insert and unconditional UPDATE. Two cutover
-- processes could both believe they owned the same run, and a crashed process
-- left a run permanently "running" with no owner. Add an explicit owner token
-- and expiry. The SQLite -> PostgreSQL importer renews the lease on every table
-- transition; a different live token blocks resume.
--
-- This is expand-only and re-runnable on databases created by the old 0001:
-- ADD COLUMN IF NOT EXISTS gives existing rows the empty/unexpired default.
-- Rollback: ALTER TABLE import_run DROP COLUMN lease_token, DROP COLUMN
-- lease_expires_at. The old importer ignores both columns.

BEGIN;

ALTER TABLE import_run
    ADD COLUMN IF NOT EXISTS lease_token TEXT NOT NULL DEFAULT '';
ALTER TABLE import_run
    ADD COLUMN IF NOT EXISTS lease_expires_at BIGINT NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_import_run_lease
    ON import_run(lease_token, lease_expires_at);

COMMIT;
