-- ============================================================================
-- 0039_import_run_lease.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G00/0003_import_run_lease.sql
-- ============================================================================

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


ALTER TABLE import_run
    ADD COLUMN IF NOT EXISTS lease_token TEXT NOT NULL DEFAULT '';
ALTER TABLE import_run
    ADD COLUMN IF NOT EXISTS lease_expires_at BIGINT NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_import_run_lease
    ON import_run(lease_token, lease_expires_at);

