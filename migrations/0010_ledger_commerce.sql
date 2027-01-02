-- ============================================================================
-- 0010_ledger_commerce.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G06/0001_ledger_commerce.sql
-- ============================================================================

-- G06 迁移草稿：不可变账本 + commerce 业务表（PostgreSQL）
--
-- 本文件是无编号提案，由 G00 分配唯一迁移编号后串行落主干。
-- 采用 expand -> backfill -> switch -> contract；本提案只包含 expand 阶段：
-- 全部为新增表/索引，不修改既有表，旧二进制可继续运行。
--
-- 与 SQLite 实现（crates/ledger/src/schema.rs、crates/features/commerce/src/schema.rs）
-- 字段一一对应。金额/时间为 BIGINT：金额是最小单位整数，时间是 Unix 毫秒。
-- 不在数据库里存任何余额列；余额只能由 ledger_entries 聚合导出。


-- ---------------------------------------------------------------------------
-- 账本（G06-01）
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS ledger_accounts (
    name          TEXT PRIMARY KEY,
    kind          TEXT NOT NULL CHECK (kind IN ('wallet', 'advertiser', 'marketing', 'revenue', 'escrow', 'clearing')),
    currency      TEXT NOT NULL,
    fund_class    TEXT NOT NULL CHECK (fund_class IN ('virtual', 'real')),
    owner_id      TEXT NOT NULL DEFAULT '',
    created_at    BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ledger_accounts_owner
    ON ledger_accounts(owner_id, currency);

CREATE TABLE IF NOT EXISTS ledger_journals (
    id             TEXT PRIMARY KEY,
    business_key   TEXT NOT NULL UNIQUE,
    kind           TEXT NOT NULL,
    currency       TEXT NOT NULL,
    -- 声明式 typed asset（规范形态 `CNY/2`）；空串表示这笔 journal 未声明。
    -- 借 Formance 的 asset 形状（`internal/pkg/filterexpr/parser.go:819` 的
    -- splitAsset：只接受规范写法），非规范形态在 Rust 层就被拒绝，
    -- 落库的永远是 `Asset::canonical()` 那一种写法。
    asset          TEXT NOT NULL DEFAULT '',
    -- 记账附带的键值信息；长度前缀编码，与 SQLite 实现同格式。
    -- 大小上限借 Formance `internal/domain/metadata_limits.go:40-45`
    -- （128 条 / 键 256B / 值 16KiB / 单笔记账 64KiB），由 Rust 层校验。
    metadata       TEXT NOT NULL DEFAULT '',
    -- 入账那一刻声明的分录条数；配合下面的触发器，事后往既有 journal
    -- 追加一条（把配平的账做歪）会被数据库拒绝。
    entry_count    INTEGER NOT NULL DEFAULT 0,
    request_digest TEXT NOT NULL,
    created_at     BIGINT NOT NULL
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
CREATE INDEX IF NOT EXISTS idx_ledger_entries_account
    ON ledger_entries(account, id);
CREATE INDEX IF NOT EXISTS idx_ledger_entries_created
    ON ledger_entries(created_at, currency);

-- 分录不可编辑：纠错只能追加反向分录。
CREATE OR REPLACE FUNCTION ledger_entries_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ledger_entries is append-only';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_ledger_entries_immutable ON ledger_entries;
CREATE TRIGGER trg_ledger_entries_immutable
    BEFORE UPDATE OR DELETE ON ledger_entries
    FOR EACH ROW EXECUTE FUNCTION ledger_entries_immutable();

-- "多借多贷必须平衡"不能只是写入前的一次 Rust 校验：历史 journal 如果被
-- 追加一条分录，配平就被破坏了。entry_count 在入账那一刻声明，之后
-- 任何让同一 journal 的分录数超出声明值的插入都在这里撞死。
-- （对应 SQLite 侧 crates/ledger/src/schema.rs 的
-- trg_ledger_entries_no_extra_row。）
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
CREATE TRIGGER trg_ledger_entries_frozen_set
    AFTER INSERT ON ledger_entries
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
CREATE INDEX IF NOT EXISTS idx_ledger_holds_account
    ON ledger_holds(account, status);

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

-- 分录头同样不可改写：business_key 是全平台幂等键，改它等于把一笔钱挪到
-- 另一个操作号下，重放判定会失效。
CREATE OR REPLACE FUNCTION ledger_journals_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ledger_journals is append-only';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_ledger_journals_immutable ON ledger_journals;
CREATE TRIGGER trg_ledger_journals_immutable
    BEFORE UPDATE OR DELETE ON ledger_journals
    FOR EACH ROW EXECUTE FUNCTION ledger_journals_immutable();

-- 日结是快照：能改写快照，"日结余额与分录一致"就只是口号。
CREATE OR REPLACE FUNCTION ledger_closings_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ledger_closings is an immutable snapshot';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_ledger_closings_immutable ON ledger_closings;
CREATE TRIGGER trg_ledger_closings_immutable
    BEFORE UPDATE OR DELETE ON ledger_closings
    FOR EACH ROW EXECUTE FUNCTION ledger_closings_immutable();

DROP TRIGGER IF EXISTS trg_ledger_closing_balances_immutable ON ledger_closing_balances;
CREATE TRIGGER trg_ledger_closing_balances_immutable
    BEFORE UPDATE OR DELETE ON ledger_closing_balances
    FOR EACH ROW EXECUTE FUNCTION ledger_closings_immutable();

-- ---------------------------------------------------------------------------
-- commerce（G06-02 .. G06-05）
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS commerce_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_payment_intents (
    id             TEXT PRIMARY KEY,
    business_key   TEXT NOT NULL UNIQUE,
    request_digest TEXT NOT NULL,
    direction      TEXT NOT NULL CHECK (direction IN ('order', 'topup')),
    actor_id       TEXT NOT NULL,
    payee_id       TEXT NOT NULL,
    amount_minor   BIGINT NOT NULL CHECK (amount_minor > 0),
    currency       TEXT NOT NULL,
    status         TEXT NOT NULL,
    provider       TEXT NOT NULL,
    provider_ref   TEXT,
    nonce_hash     TEXT NOT NULL,
    qr_token_hash  TEXT NOT NULL,
    expires_at     BIGINT NOT NULL,
    refunded_minor BIGINT NOT NULL DEFAULT 0 CHECK (refunded_minor >= 0),
    version        BIGINT NOT NULL DEFAULT 0,
    created_at     BIGINT NOT NULL,
    updated_at     BIGINT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_intents_provider_ref
    ON commerce_payment_intents(provider, provider_ref)
    WHERE provider_ref IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_intents_payee
    ON commerce_payment_intents(payee_id, status);

CREATE TABLE IF NOT EXISTS commerce_payment_events (
    event_id       TEXT PRIMARY KEY,
    intent_id      TEXT NOT NULL REFERENCES commerce_payment_intents(id),
    kind           TEXT NOT NULL,
    provider_ref   TEXT NOT NULL,
    amount_minor   BIGINT NOT NULL,
    currency       TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    received_at    BIGINT NOT NULL,
    applied        BOOLEAN NOT NULL,
    reason         TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_payment_events_intent
    ON commerce_payment_events(intent_id, received_at);

-- 供应商回调操作台账（G06-02 / PAYMENT-CALLBACK-REPLAY）。
-- operation_id 是平台统一的长操作把手，也是本端点的幂等键：
-- 同 operation_id + 同业务摘要 → 返回首次结果且零副作用；
-- 同 operation_id + 异业务摘要 → IDEMPOTENCY_CONFLICT；
-- 换 operation_id 再投同一 event_id → REPLAY（由事件表去重兜底）。
-- 本表与分录、事件行同事务写入，因此崩溃后重投只会有一次效果。
CREATE TABLE IF NOT EXISTS commerce_provider_callbacks (
    id             TEXT PRIMARY KEY,
    business_key   TEXT NOT NULL UNIQUE,
    operation_id   TEXT NOT NULL UNIQUE,
    event_id       TEXT NOT NULL,
    intent_id      TEXT NOT NULL REFERENCES commerce_payment_intents(id),
    kind           TEXT NOT NULL,
    provider_ref   TEXT NOT NULL,
    amount_minor   BIGINT NOT NULL CHECK (amount_minor > 0),
    currency       TEXT NOT NULL,
    request_digest TEXT NOT NULL,
    result_json    TEXT NOT NULL,
    applied        BOOLEAN NOT NULL,
    reason         TEXT NOT NULL DEFAULT '',
    received_at    BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_provider_callbacks_event
    ON commerce_provider_callbacks(event_id);
CREATE INDEX IF NOT EXISTS idx_provider_callbacks_intent
    ON commerce_provider_callbacks(intent_id, received_at);

CREATE TABLE IF NOT EXISTS commerce_cards (
    id             TEXT PRIMARY KEY,
    business_key   TEXT NOT NULL UNIQUE,
    owner_id       TEXT NOT NULL,
    provider       TEXT NOT NULL,
    provider_token TEXT NOT NULL,
    brand          TEXT NOT NULL,
    last4          TEXT NOT NULL CHECK (last4 ~ '^[0-9]{4}$'),
    exp_month      INTEGER NOT NULL CHECK (exp_month BETWEEN 1 AND 12),
    exp_year       INTEGER NOT NULL,
    status         TEXT NOT NULL,
    request_digest TEXT NOT NULL DEFAULT '',
    created_at     BIGINT NOT NULL,
    updated_at     BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cards_owner ON commerce_cards(owner_id, status);

CREATE TABLE IF NOT EXISTS commerce_topups (
    id           TEXT PRIMARY KEY,
    business_key TEXT NOT NULL UNIQUE,
    actor_id     TEXT NOT NULL,
    intent_id    TEXT NOT NULL UNIQUE REFERENCES commerce_payment_intents(id),
    amount_minor BIGINT NOT NULL,
    currency     TEXT NOT NULL,
    status       TEXT NOT NULL,
    provider_ref TEXT,
    created_at   BIGINT NOT NULL,
    updated_at   BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_withdrawals (
    id           TEXT PRIMARY KEY,
    business_key TEXT NOT NULL UNIQUE,
    actor_id     TEXT NOT NULL,
    amount_minor BIGINT NOT NULL,
    currency     TEXT NOT NULL,
    status       TEXT NOT NULL,
    hold_key     TEXT NOT NULL UNIQUE,
    provider_ref TEXT,
    account_ref  TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    updated_at   BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_withdrawals_actor
    ON commerce_withdrawals(actor_id, status);

CREATE TABLE IF NOT EXISTS commerce_refunds (
    id           TEXT PRIMARY KEY,
    business_key TEXT NOT NULL UNIQUE,
    intent_id    TEXT NOT NULL REFERENCES commerce_payment_intents(id),
    actor_id     TEXT NOT NULL,
    amount_minor BIGINT NOT NULL,
    currency     TEXT NOT NULL,
    status       TEXT NOT NULL,
    hold_key     TEXT NOT NULL DEFAULT '',
    provider_ref TEXT,
    created_at   BIGINT NOT NULL,
    updated_at   BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_refunds_intent ON commerce_refunds(intent_id);

CREATE TABLE IF NOT EXISTS commerce_reconciliation_exceptions (
    id           TEXT PRIMARY KEY,
    run_id       TEXT NOT NULL,
    provider_ref TEXT NOT NULL,
    local_kind   TEXT NOT NULL,
    local_id     TEXT NOT NULL,
    amount_minor BIGINT NOT NULL,
    currency     TEXT NOT NULL,
    reason       TEXT NOT NULL,
    status       TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    resolved_by  TEXT,
    approval_ref TEXT,
    journal_key  TEXT
);
CREATE INDEX IF NOT EXISTS idx_recon_run
    ON commerce_reconciliation_exceptions(run_id, status);

CREATE TABLE IF NOT EXISTS commerce_transfers (
    id                TEXT PRIMARY KEY,
    business_key      TEXT NOT NULL UNIQUE,
    sender_id         TEXT NOT NULL,
    payee_id          TEXT NOT NULL,
    amount_minor      BIGINT NOT NULL,
    currency          TEXT NOT NULL,
    memo              TEXT NOT NULL,
    status            TEXT NOT NULL,
    confirmation_hash TEXT NOT NULL,
    nonce_hash        TEXT NOT NULL UNIQUE,
    hold_key          TEXT NOT NULL UNIQUE,
    expires_at        BIGINT NOT NULL,
    created_at        BIGINT NOT NULL,
    updated_at        BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_transfers_actor
    ON commerce_transfers(sender_id, payee_id, status);

CREATE TABLE IF NOT EXISTS commerce_nonces (
    nonce_hash TEXT PRIMARY KEY,
    purpose    TEXT NOT NULL,
    used_at    BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_redpackets (
    id           TEXT PRIMARY KEY,
    business_key TEXT NOT NULL UNIQUE,
    sender_id    TEXT NOT NULL,
    conv_id      TEXT NOT NULL,
    total_minor  BIGINT NOT NULL CHECK (total_minor > 0),
    count        INTEGER NOT NULL CHECK (count BETWEEN 1 AND 100),
    currency     TEXT NOT NULL,
    status       TEXT NOT NULL,
    memo         TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    expires_at   BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_redpackets_expiry
    ON commerce_redpackets(status, expires_at);

CREATE TABLE IF NOT EXISTS commerce_redpacket_shares (
    packet_id    TEXT NOT NULL REFERENCES commerce_redpackets(id),
    slot         INTEGER NOT NULL,
    amount_minor BIGINT NOT NULL CHECK (amount_minor > 0),
    claimed_by   TEXT,
    claimed_at   BIGINT,
    PRIMARY KEY (packet_id, slot)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_redpacket_share_claimer
    ON commerce_redpacket_shares(packet_id, claimed_by)
    WHERE claimed_by IS NOT NULL;

CREATE TABLE IF NOT EXISTS commerce_redpacket_claims (
    packet_id    TEXT NOT NULL REFERENCES commerce_redpackets(id),
    user_id      TEXT NOT NULL,
    amount_minor BIGINT NOT NULL,
    claimed_at   BIGINT NOT NULL,
    PRIMARY KEY (packet_id, user_id)
);

CREATE TABLE IF NOT EXISTS commerce_entitlement_rules (
    issuer_id  TEXT NOT NULL,
    kind       TEXT NOT NULL,
    version    BIGINT NOT NULL,
    rule_json  TEXT NOT NULL,
    digest     TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (issuer_id, kind, version)
);

CREATE TABLE IF NOT EXISTS commerce_entitlements (
    id            TEXT PRIMARY KEY,
    business_key  TEXT NOT NULL UNIQUE,
    issuer_id     TEXT NOT NULL,
    owner_id      TEXT,
    kind          TEXT NOT NULL,
    rule_issuer   TEXT NOT NULL,
    rule_kind     TEXT NOT NULL,
    rule_version  BIGINT NOT NULL,
    status        TEXT NOT NULL,
    valid_from    BIGINT NOT NULL,
    valid_to      BIGINT NOT NULL,
    payload_json  TEXT NOT NULL,
    issued_at     BIGINT NOT NULL,
    redeemed_at   BIGINT
);
CREATE INDEX IF NOT EXISTS idx_entitlements_owner
    ON commerce_entitlements(owner_id, status);

CREATE TABLE IF NOT EXISTS commerce_redemption_tokens (
    token_hash     TEXT PRIMARY KEY,
    entitlement_id TEXT NOT NULL REFERENCES commerce_entitlements(id),
    business_key   TEXT NOT NULL UNIQUE,
    expires_at     BIGINT NOT NULL,
    used_at        BIGINT,
    created_at     BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_redemptions (
    id             TEXT PRIMARY KEY,
    business_key   TEXT NOT NULL UNIQUE,
    entitlement_id TEXT NOT NULL REFERENCES commerce_entitlements(id),
    actor_id       TEXT NOT NULL,
    token_hash     TEXT NOT NULL UNIQUE,
    redeemed_at    BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS commerce_orders (
    id                 TEXT PRIMARY KEY,
    business_key       TEXT NOT NULL UNIQUE,
    actor_id           TEXT NOT NULL,
    payee_id           TEXT NOT NULL,
    quote_ref          TEXT NOT NULL,
    amount_minor       BIGINT NOT NULL,
    currency           TEXT NOT NULL,
    status             TEXT NOT NULL,
    payment_intent_id  TEXT REFERENCES commerce_payment_intents(id),
    provider_order_ref TEXT,
    version            BIGINT NOT NULL DEFAULT 0,
    created_at         BIGINT NOT NULL,
    updated_at         BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_orders_actor ON commerce_orders(actor_id, status);

CREATE TABLE IF NOT EXISTS commerce_outbox (
    event_id     TEXT PRIMARY KEY,
    aggregate_id TEXT NOT NULL,
    event_type   TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    published_at BIGINT
);
CREATE INDEX IF NOT EXISTS idx_outbox_unpublished
    ON commerce_outbox(published_at, created_at);

INSERT INTO commerce_meta(key, value)
VALUES ('schema_version', '1')
ON CONFLICT (key) DO NOTHING;


-- ---------------------------------------------------------------------------
-- 回填与切换（本提案不需要，但保留检查项给 G00）
-- ---------------------------------------------------------------------------
-- 1. 新库直接执行本文件；旧库无 commerce 表，不存在数据回填。
-- 2. ledger_entries 一旦有数据即不可 UPDATE/DELETE；如需纠错，追加反向分录。
-- 3. 切换阶段由 G00 校验：
--      SELECT currency FROM ledger_entries GROUP BY currency HAVING SUM(amount_minor) <> 0;
--    必须零行。
-- 4. 不提供破坏性 down migration；回滚策略见 ROLLBACK.md。
