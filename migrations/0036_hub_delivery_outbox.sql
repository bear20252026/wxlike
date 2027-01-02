-- ============================================================================
-- 0036_hub_delivery_outbox.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G03/0006_hub_delivery_outbox_pg.sql
-- ============================================================================

-- M040 hub delivery_outbox 的 PG 原生落点（#684 后续）。
-- 列语义对齐 crates/core/src/store.rs 的 delivery_outbox：一条消息对每个收件人的
-- 投递状态，重试同 msg_id 时只补投 pending 收件人；`msg_id` 为信封 msg_id 的 hex。
CREATE TABLE IF NOT EXISTS hub_delivery_outbox (
    msg_id     TEXT NOT NULL,
    recipient  TEXT NOT NULL,
    state      TEXT NOT NULL DEFAULT 'pending',
    attempts   INTEGER NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (msg_id, recipient)
);

CREATE INDEX IF NOT EXISTS idx_hub_delivery_pending
    ON hub_delivery_outbox(state, updated_at);
