-- #683 R2：commerce / publishing 的 9 张 admin 平行表已迁到
-- wxlike-commerce（commerce_*）与 wxlike-publishing（publishing.*）；旧库前向删除，
-- 新库在 0001 建完立即由本迁移删除，admin schema 不再保留副本。
DROP TABLE IF EXISTS g14_card_redeem;
DROP TABLE IF EXISTS g14_refund;
DROP TABLE IF EXISTS g14_recon_diff;
DROP TABLE IF EXISTS g14_order;
DROP TABLE IF EXISTS g14_card;
DROP TABLE IF EXISTS g14_merchant;
DROP TABLE IF EXISTS g14_review_item;
DROP TABLE IF EXISTS g14_mini_release;
DROP TABLE IF EXISTS g14_service_config;
PRAGMA user_version = 6;
