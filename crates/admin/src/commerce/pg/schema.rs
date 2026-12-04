/// 测试库专用 g14 commerce 表 PG DDL（忠实翻译 `0001_g14_ops.sql` 的 commerce 段）。
pub const PG_G14_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS g14_merchant (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    state         TEXT NOT NULL DEFAULT 'active',
    payout_masked TEXT NOT NULL DEFAULT '',
    created_at    BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS g14_card (
    id               TEXT PRIMARY KEY,
    merchant_id      TEXT NOT NULL REFERENCES g14_merchant(id),
    title            TEXT NOT NULL,
    face_value_cents BIGINT NOT NULL CHECK (face_value_cents > 0),
    state            TEXT NOT NULL DEFAULT 'active',
    issued_at        BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_g14_card_merchant ON g14_card(merchant_id, state);

CREATE TABLE IF NOT EXISTS g14_card_redeem (
    id          TEXT PRIMARY KEY,
    card_id     TEXT NOT NULL REFERENCES g14_card(id),
    order_id    TEXT NOT NULL,
    amount_cents BIGINT NOT NULL,
    at_ms        BIGINT NOT NULL,
    UNIQUE (card_id, order_id)
);
CREATE INDEX IF NOT EXISTS idx_g14_redeem_card ON g14_card_redeem(card_id, at_ms);

CREATE TABLE IF NOT EXISTS g14_order (
    id           TEXT PRIMARY KEY,
    merchant_id  TEXT NOT NULL REFERENCES g14_merchant(id),
    internal_no  TEXT NOT NULL UNIQUE,
    external_no  TEXT NOT NULL DEFAULT '',
    amount_cents BIGINT NOT NULL CHECK (amount_cents > 0),
    currency     TEXT NOT NULL DEFAULT 'CNY',
    state        TEXT NOT NULL DEFAULT 'paid',
    created_at   BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_g14_order_merchant ON g14_order(merchant_id, state);

CREATE TABLE IF NOT EXISTS g14_refund (
    id               TEXT PRIMARY KEY,
    order_id         TEXT NOT NULL REFERENCES g14_order(id),
    amount_cents     BIGINT NOT NULL CHECK (amount_cents > 0),
    state            TEXT NOT NULL DEFAULT 'pending',
    reason           TEXT NOT NULL DEFAULT '',
    requested_by     TEXT NOT NULL DEFAULT '',
    approved_by      TEXT,
    second_approver  TEXT,
    idem             TEXT NOT NULL UNIQUE,
    created_at       BIGINT NOT NULL,
    updated_at       BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_g14_refund_order ON g14_refund(order_id, state);

CREATE TABLE IF NOT EXISTS g14_journal (
    id           TEXT PRIMARY KEY,
    entry_no     TEXT NOT NULL,
    line_no      BIGINT NOT NULL,
    account      TEXT NOT NULL,
    direction    TEXT NOT NULL CHECK (direction IN ('debit', 'credit')),
    amount_cents BIGINT NOT NULL CHECK (amount_cents > 0),
    memo         TEXT NOT NULL DEFAULT '',
    source       TEXT NOT NULL DEFAULT 'manual',
    created_by   TEXT NOT NULL DEFAULT '',
    created_at   BIGINT NOT NULL,
    UNIQUE (entry_no, line_no)
);
CREATE INDEX IF NOT EXISTS idx_g14_journal_entry ON g14_journal(entry_no);

CREATE OR REPLACE FUNCTION g14_journal_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'g14_journal is append-only';
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS trg_g14_journal_immutable ON g14_journal;
CREATE TRIGGER trg_g14_journal_immutable BEFORE UPDATE OR DELETE ON g14_journal
    FOR EACH ROW EXECUTE FUNCTION g14_journal_immutable();

CREATE TABLE IF NOT EXISTS g14_recon_diff (
    id                 TEXT PRIMARY KEY,
    batch              TEXT NOT NULL,
    external_no        TEXT NOT NULL,
    internal_no        TEXT NOT NULL DEFAULT '',
    kind               TEXT NOT NULL,
    amount_delta_cents BIGINT NOT NULL DEFAULT 0,
    state              TEXT NOT NULL DEFAULT 'open',
    note               TEXT NOT NULL DEFAULT '',
    resolved_by        TEXT,
    resolved_at        BIGINT,
    UNIQUE (batch, external_no)
);
CREATE INDEX IF NOT EXISTS idx_g14_recon_batch ON g14_recon_diff(batch, state);
"#;
