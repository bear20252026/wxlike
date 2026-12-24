-- #683 R2：发布域自有 schema（wxlike-publishing），并把 admin 自带 commerce/publishing
-- 平行表迁走/退役。旧库数据在 DROP 前按能映射的域事实搬迁；不再保留 admin.g14_* 副本。
CREATE SCHEMA IF NOT EXISTS publishing;

CREATE TABLE IF NOT EXISTS publishing.review_item (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    version      TEXT NOT NULL,
    rule_version TEXT NOT NULL,
    state        TEXT NOT NULL,
    submitted_by TEXT NOT NULL DEFAULT '',
    decided_by   TEXT,
    reason       TEXT NOT NULL DEFAULT '',
    created_at   BIGINT NOT NULL,
    decided_at   BIGINT,
    idem         TEXT NOT NULL UNIQUE
);
CREATE INDEX IF NOT EXISTS idx_publishing_review_state
    ON publishing.review_item(kind, state, created_at);

CREATE TABLE IF NOT EXISTS publishing.service_config (
    service_id TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    category   TEXT NOT NULL,
    regions    TEXT NOT NULL DEFAULT '[]',
    enabled    INTEGER NOT NULL DEFAULT 0,
    key_ref    TEXT NOT NULL DEFAULT '',
    version    BIGINT NOT NULL DEFAULT 1,
    updated_at BIGINT NOT NULL,
    updated_by TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS publishing.mini_release (
    id           TEXT PRIMARY KEY,
    app_id       TEXT NOT NULL,
    version      TEXT NOT NULL,
    state        TEXT NOT NULL,
    signed_by    TEXT,
    published_by TEXT,
    signature    TEXT,
    idem         TEXT NOT NULL UNIQUE,
    created_at   BIGINT NOT NULL,
    updated_at   BIGINT NOT NULL,
    UNIQUE(app_id, version)
);

CREATE TABLE IF NOT EXISTS publishing.visibility_command (
    idem         TEXT PRIMARY KEY,
    actor        TEXT NOT NULL,
    subject_kind TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    state        TEXT NOT NULL,
    note         TEXT NOT NULL DEFAULT '',
    reference    TEXT NOT NULL,
    created_at   BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS publishing.release_command (
    idem       TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    actor      TEXT NOT NULL,
    app_id     TEXT NOT NULL,
    version    TEXT NOT NULL,
    reference  TEXT NOT NULL,
    created_at BIGINT NOT NULL
);

DO $$
BEGIN
    IF to_regclass('admin.g14_review_item') IS NOT NULL THEN
        INSERT INTO publishing.review_item
            (id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at,idem)
        SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at,idem
        FROM admin.g14_review_item
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_mini_release') IS NOT NULL THEN
        INSERT INTO publishing.mini_release
            (id,app_id,version,state,signed_by,published_by,signature,idem,created_at,updated_at)
        SELECT id,app_id,version,state,signed_by,published_by,signature,idem,created_at,updated_at
        FROM admin.g14_mini_release
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_service_config') IS NOT NULL THEN
        INSERT INTO publishing.service_config
            (service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by)
        SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by
        FROM admin.g14_service_config
        ON CONFLICT DO NOTHING;
    END IF;
END $$;

-- commerce 域表（commerce_merchants / commerce_refund_requests 在 0005；其余复用已有 commerce_*）。
DO $$
BEGIN
    IF to_regclass('admin.g14_merchant') IS NOT NULL THEN
        INSERT INTO commerce_merchants (id,name,state,payout_masked,created_at)
        SELECT id,name,state,payout_masked,created_at FROM admin.g14_merchant
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_card') IS NOT NULL AND to_regclass('commerce_entitlements') IS NOT NULL THEN
        INSERT INTO commerce_entitlements
            (id,business_key,issuer_id,owner_id,kind,rule_issuer,rule_kind,rule_version,status,valid_from,valid_to,payload_json,issued_at,redeemed_at)
        SELECT id, 'migrated-card:'||id, merchant_id, NULL, 'coupon', merchant_id, 'coupon', 1,
               CASE WHEN state='active' THEN 'active' ELSE state END,
               issued_at, issued_at + 315360000000,
               json_build_object('title',title,'face_value_cents',face_value_cents)::text,
               issued_at, NULL
        FROM admin.g14_card
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_order') IS NOT NULL AND to_regclass('commerce_orders') IS NOT NULL THEN
        INSERT INTO commerce_orders
            (id,business_key,actor_id,payee_id,quote_ref,amount_minor,currency,status,created_at,updated_at)
        SELECT id, 'migrated-order:'||id, '', merchant_id, external_no, amount_cents, currency, state, created_at, created_at
        FROM admin.g14_order
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_refund') IS NOT NULL THEN
        -- 旧 approved 退款没有真实 ledger 出账/apply_ref，迁移为显式 migration_hold
        -- 待人工核对补账，绝不伪造 apply_ref='migrated' 冒充已执行。
        INSERT INTO commerce_refund_requests
            (id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at)
        SELECT id,order_id,amount_cents,
               CASE WHEN state='approved' THEN 'migration_hold' ELSE state END,
               reason,requested_by,approved_by,second_approver,idem,'',
               created_at,updated_at
        FROM admin.g14_refund
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_card_redeem') IS NOT NULL
       AND to_regclass('commerce_redemptions') IS NOT NULL THEN
        -- 旧卡券核销逐条映射到 commerce_redemptions；保留原 id/卡券/核销时间，
        -- business_key/token_hash 用确定性迁移标记便于审计追溯，actor 从订单作者回填。
        INSERT INTO commerce_redemptions
            (id,business_key,entitlement_id,actor_id,token_hash,redeemed_at)
        SELECT r.id,
               'migrated-redeem:'||r.id,
               r.card_id,
               COALESCE((SELECT o.actor_id FROM commerce_orders o WHERE o.id=r.order_id), ''),
               'migrated-redeem:'||r.id,
               r.at_ms
        FROM admin.g14_card_redeem r
        ON CONFLICT DO NOTHING;
    END IF;
    IF to_regclass('admin.g14_recon_diff') IS NOT NULL AND to_regclass('commerce_reconciliation_exceptions') IS NOT NULL THEN
        INSERT INTO commerce_reconciliation_exceptions
            (id,run_id,provider_ref,local_kind,local_id,amount_minor,currency,reason,status,created_at,resolved_by,approval_ref,journal_key)
        SELECT id,batch,external_no,kind,internal_no,amount_delta_cents,'CNY',note,
               CASE WHEN state='open' THEN 'open' ELSE 'resolved' END,
               COALESCE(resolved_at, 0), resolved_by,
               CASE WHEN state='open' THEN NULL ELSE 'admin:'||state||':migrated' END,
               NULL
        FROM admin.g14_recon_diff
        ON CONFLICT DO NOTHING;
    END IF;
END $$;

-- 先删子表（FK 依赖方），再删父表，避免 PostgreSQL 依赖错误。
DROP TABLE IF EXISTS admin.g14_card_redeem;
DROP TABLE IF EXISTS admin.g14_refund;
DROP TABLE IF EXISTS admin.g14_recon_diff;
DROP TABLE IF EXISTS admin.g14_order;
DROP TABLE IF EXISTS admin.g14_card;
DROP TABLE IF EXISTS admin.g14_merchant;
DROP TABLE IF EXISTS admin.g14_review_item;
DROP TABLE IF EXISTS admin.g14_mini_release;
DROP TABLE IF EXISTS admin.g14_service_config;
