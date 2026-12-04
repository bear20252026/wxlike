/// 账本 PG schema（`ledger_*` 六张表 + 不可变触发器）。
///
/// 逐字取自 `schema/proposals/G06/0001_ledger_commerce.sql` 的账本段（G06-01），
/// 测试在自建临时 schema/库中执行；生产迁移由 G00 统一落主干，本常量不替代迁移。
pub const PG_LEDGER_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS ledger_accounts (
    name          TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    currency      TEXT NOT NULL,
    fund_class    TEXT NOT NULL,
    owner_id      TEXT NOT NULL DEFAULT '',
    created_at    BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ledger_accounts_owner ON ledger_accounts(owner_id, currency);

CREATE TABLE IF NOT EXISTS ledger_journals (
    id TEXT PRIMARY KEY, business_key TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL, currency TEXT NOT NULL,
    asset TEXT NOT NULL DEFAULT '', metadata TEXT NOT NULL DEFAULT '',
    entry_count INTEGER NOT NULL DEFAULT 0, request_digest TEXT NOT NULL,
    created_at BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS ledger_entries (
    id           BIGSERIAL PRIMARY KEY,
    journal_id   TEXT NOT NULL REFERENCES ledger_journals(id),
    seq          INTEGER NOT NULL,
    account      TEXT NOT NULL REFERENCES ledger_accounts(name),
    amount_minor BIGINT NOT NULL CHECK (amount_minor <> 0),
    currency     TEXT NOT NULL,
    memo         TEXT NOT NULL DEFAULT '',
    created_at   BIGINT NOT NULL,
    UNIQUE (journal_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_ledger_entries_account ON ledger_entries(account, id);
CREATE INDEX IF NOT EXISTS idx_ledger_entries_created ON ledger_entries(created_at, currency);

CREATE OR REPLACE FUNCTION ledger_entries_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ledger_entries is append-only';
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS trg_ledger_entries_immutable ON ledger_entries;
CREATE TRIGGER trg_ledger_entries_immutable BEFORE UPDATE OR DELETE ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_entries_immutable();

CREATE OR REPLACE FUNCTION ledger_entries_frozen_set() RETURNS trigger AS $$
BEGIN
    IF (SELECT COUNT(*) FROM ledger_entries WHERE journal_id = NEW.journal_id) >
       (SELECT entry_count FROM ledger_journals WHERE id = NEW.journal_id) THEN
        RAISE EXCEPTION 'journal entry set is frozen at posting time';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS trg_ledger_entries_frozen_set ON ledger_entries;
CREATE TRIGGER trg_ledger_entries_frozen_set AFTER INSERT ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_entries_frozen_set();

CREATE TABLE IF NOT EXISTS ledger_holds (
    business_key   TEXT PRIMARY KEY,
    account        TEXT NOT NULL REFERENCES ledger_accounts(name),
    amount_minor   BIGINT NOT NULL CHECK (amount_minor > 0),
    currency       TEXT NOT NULL,
    status         TEXT NOT NULL,
    journal_id     TEXT,
    request_digest TEXT NOT NULL,
    created_at     BIGINT NOT NULL,
    updated_at     BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ledger_holds_account ON ledger_holds(account, status);

CREATE TABLE IF NOT EXISTS ledger_closings (
    day            TEXT NOT NULL,
    currency       TEXT NOT NULL,
    start_ms       BIGINT NOT NULL,
    end_ms         BIGINT NOT NULL,
    debit_minor    BIGINT NOT NULL,
    credit_minor   BIGINT NOT NULL,
    entry_count    BIGINT NOT NULL,
    locked_minor   BIGINT NOT NULL,
    balance_total  BIGINT NOT NULL,
    checksum       TEXT NOT NULL,
    closed_at      BIGINT NOT NULL,
    PRIMARY KEY (day, currency)
);

CREATE TABLE IF NOT EXISTS ledger_closing_balances (
    day           TEXT NOT NULL,
    currency      TEXT NOT NULL,
    account       TEXT NOT NULL,
    balance_minor BIGINT NOT NULL,
    PRIMARY KEY (day, currency, account)
);

CREATE OR REPLACE FUNCTION ledger_journals_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ledger_journals is append-only';
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS trg_ledger_journals_immutable ON ledger_journals;
CREATE TRIGGER trg_ledger_journals_immutable BEFORE UPDATE OR DELETE ON ledger_journals
    FOR EACH ROW EXECUTE FUNCTION ledger_journals_immutable();

CREATE OR REPLACE FUNCTION ledger_closings_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ledger_closings is an immutable snapshot';
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS trg_ledger_closings_immutable ON ledger_closings;
CREATE TRIGGER trg_ledger_closings_immutable BEFORE UPDATE OR DELETE ON ledger_closings
    FOR EACH ROW EXECUTE FUNCTION ledger_closings_immutable();
DROP TRIGGER IF EXISTS trg_ledger_closing_balances_immutable ON ledger_closing_balances;
CREATE TRIGGER trg_ledger_closing_balances_immutable BEFORE UPDATE OR DELETE ON ledger_closing_balances
    FOR EACH ROW EXECUTE FUNCTION ledger_closings_immutable();
"#;
