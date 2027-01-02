-- ============================================================================
-- 0027_commerce_pg_alignment.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G06/0003_commerce_pg_alignment.sql
-- ============================================================================

-- M031 G06 commerce PG 对齐：补 commerce_redpackets.cover_id。
--
-- 背景：#684 Stage 3B-1d（commerce.db → PostgreSQL）。
-- M010（G06/0001_ledger_commerce.sql）发布时 commerce_redpackets 漏列
-- `cover_id`，而 SQLite 侧 `crates/features/commerce/src/schema.rs` 已有
-- `cover_id TEXT NOT NULL DEFAULT ''`（含老库 ensure_column 补列）且
-- redpackets/core.rs 在创建/读取红包时依赖该列。PG 化前必须把列补齐，
-- 使生产 PG schema 与 SQLite 现状逐列一致。
--
-- 约定：
--   * M010 已发布，append-only，不修改 0001 本体；本文件为前向修正迁移。
--   * 幂等：ADD COLUMN IF NOT EXISTS，可重入；已有行取默认空串。
--   * 回滚：保留列无害（旧代码忽略多余列）；如需彻底回滚
--     `ALTER TABLE commerce_redpackets DROP COLUMN IF EXISTS cover_id;`。

ALTER TABLE commerce_redpackets
    ADD COLUMN IF NOT EXISTS cover_id TEXT NOT NULL DEFAULT '';
