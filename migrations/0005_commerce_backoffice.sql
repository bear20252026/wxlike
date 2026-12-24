-- #683 R2：G14 商户/退款审批域表归 wxlike-commerce，admin schema 不再平行维护。
CREATE TABLE IF NOT EXISTS commerce_merchants (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    state         TEXT NOT NULL DEFAULT 'active',
    payout_masked TEXT NOT NULL DEFAULT '',
    created_at    BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_refund_requests (
    id              TEXT PRIMARY KEY,
    order_id        TEXT NOT NULL,
    amount_cents    BIGINT NOT NULL CHECK (amount_cents > 0),
    state           TEXT NOT NULL DEFAULT 'pending',
    reason          TEXT NOT NULL DEFAULT '',
    requested_by    TEXT NOT NULL DEFAULT '',
    approved_by     TEXT,
    second_approver TEXT,
    idem            TEXT NOT NULL UNIQUE,
    apply_ref       TEXT NOT NULL DEFAULT '',
    created_at      BIGINT NOT NULL,
    updated_at      BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_refund_requests_order
    ON commerce_refund_requests(order_id, state);
