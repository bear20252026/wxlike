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
