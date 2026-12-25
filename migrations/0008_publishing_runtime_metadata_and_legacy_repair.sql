-- #683 R2 返工（前向迁移，不改历史 0006）：
-- 1) 发布域保存真实小程序目录元数据与 release 摘要/下载地址，运行时读面不再伪造；
-- 2) 修复已应用旧 0006 的库：把伪造 apply_ref='migrated' 的旧 approved 退款转为
--    migration_hold（真实 ledger 出账前不得冒充已执行）；若旧 admin.g14_card_redeem
--    仍保留（或由备份表恢复），则前向映射到 commerce_redemptions。
-- 注意：旧 0006 已 DROP 且无备份的 admin.g14_card_redeem 无法在 SQL 中恢复，需要
-- 运维从升级前备份补录；本迁移不伪装已恢复，只在原表仍存在时做确定性映射。

ALTER TABLE publishing.mini_release
    ADD COLUMN IF NOT EXISTS manifest_digest TEXT NOT NULL DEFAULT '';
ALTER TABLE publishing.mini_release
    ADD COLUMN IF NOT EXISTS package_url TEXT NOT NULL DEFAULT '';

CREATE TABLE IF NOT EXISTS publishing.mini_app (
    app_id      TEXT PRIMARY KEY,
    name        TEXT NOT NULL DEFAULT '',
    icon        TEXT,
    description TEXT,
    origins     TEXT NOT NULL DEFAULT '[]',
    updated_by  TEXT NOT NULL DEFAULT '',
    updated_at  BIGINT NOT NULL DEFAULT 0
);

-- 旧 0006 把 approved g14_refund 写成 apply_ref='migrated'，但并没有真实 ledger
-- 出账/apply_ref；前向修正为 migration_hold + 空 apply_ref，等待人工补账。
UPDATE commerce_refund_requests
   SET state = 'migration_hold', apply_ref = ''
 WHERE state = 'approved' AND apply_ref = 'migrated';

DO $$
BEGIN
    IF to_regclass('admin.g14_card_redeem') IS NOT NULL
       AND to_regclass('commerce_redemptions') IS NOT NULL THEN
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
END $$;
