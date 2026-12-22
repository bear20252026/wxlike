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
