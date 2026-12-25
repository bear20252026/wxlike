//! #683 R2 返工 P2：旧库升级路径演练（历史 0006 + 前向 0008）。
//!
//! 在真实 PostgreSQL 上临时重建旧 `admin.g14_*` 影子表与测试数据，先执行
//! **原样历史 0006**（模拟已被旧版本应用过的库：card_redeem 被 DROP、approved
//! refund 被写成 apply_ref='migrated'），再执行前向 0008，断言：
//! - 0008 把旧 approved 退款修正为 `migration_hold` + 空 apply_ref；
//! - 0006 已 DROP 的 9 张旧表仍保持退役，0008 不重建旧表；
//! - 0008 创建真实小程序元数据表/列；
//! - 若旧 card_redeem 表仍在（备份/未跑旧 0006 的库），0008 可确定性映射。
//!
//! 整个演练在单个事务中执行后 ROLLBACK，不污染共享测试库。
use sqlx::{Executor, Postgres, Row, Transaction};

const OLD_SCHEMA: &str = r#"
CREATE SCHEMA IF NOT EXISTS admin;
CREATE TABLE IF NOT EXISTS admin.g14_merchant (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, state TEXT NOT NULL, payout_masked TEXT NOT NULL, created_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS admin.g14_card (
    id TEXT PRIMARY KEY, merchant_id TEXT NOT NULL, title TEXT NOT NULL, face_value_cents BIGINT NOT NULL,
    state TEXT NOT NULL, issued_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS admin.g14_card_redeem (
    id TEXT PRIMARY KEY, card_id TEXT NOT NULL, order_id TEXT NOT NULL, amount_cents BIGINT NOT NULL, at_ms BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS admin.g14_order (
    id TEXT PRIMARY KEY, merchant_id TEXT NOT NULL, internal_no TEXT NOT NULL, external_no TEXT NOT NULL,
    amount_cents BIGINT NOT NULL, currency TEXT NOT NULL, state TEXT NOT NULL, created_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS admin.g14_refund (
    id TEXT PRIMARY KEY, order_id TEXT NOT NULL, amount_cents BIGINT NOT NULL, state TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '', requested_by TEXT NOT NULL, approved_by TEXT, second_approver TEXT,
    idem TEXT NOT NULL, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS admin.g14_review_item (
    id TEXT PRIMARY KEY, kind TEXT NOT NULL, subject_id TEXT NOT NULL, version TEXT NOT NULL,
    rule_version TEXT NOT NULL, state TEXT NOT NULL, submitted_by TEXT NOT NULL DEFAULT '',
    decided_by TEXT, reason TEXT NOT NULL DEFAULT '', created_at BIGINT NOT NULL, decided_at BIGINT,
    idem TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS admin.g14_mini_release (
    id TEXT PRIMARY KEY, app_id TEXT NOT NULL, version TEXT NOT NULL, state TEXT NOT NULL,
    signed_by TEXT, published_by TEXT, signature TEXT, idem TEXT NOT NULL UNIQUE,
    created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS admin.g14_service_config (
    service_id TEXT PRIMARY KEY, title TEXT NOT NULL, category TEXT NOT NULL, regions TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 0, key_ref TEXT NOT NULL DEFAULT '', version BIGINT NOT NULL DEFAULT 1,
    updated_at BIGINT NOT NULL, updated_by TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS admin.g14_recon_diff (
    id TEXT PRIMARY KEY, batch TEXT NOT NULL, external_no TEXT NOT NULL, kind TEXT NOT NULL,
    internal_no TEXT NOT NULL, amount_delta_cents BIGINT NOT NULL, note TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL, resolved_at BIGINT, resolved_by TEXT
);
"#;

const MIGRATION_0006: &str =
    include_str!("../../../migrations/0006_publishing_domain_and_admin_table_drop.sql");
const MIGRATION_0008: &str =
    include_str!("../../../migrations/0008_publishing_runtime_metadata_and_legacy_repair.sql");

async fn one_i64(tx: &mut Transaction<'_, Postgres>, sql: String) -> i64 {
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
        .fetch_one(&mut **tx)
        .await
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_old_db_migration_rehearsal_maps_redeem_and_holds_legacy_refund() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let pool = sqlx::PgPool::connect(&url)
        .await
        .expect("postgres async pool");
    let mut tx = pool.begin().await.expect("begin migration rehearsal tx");
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos()
        .to_string();

    tx.execute(OLD_SCHEMA)
        .await
        .expect("create legacy admin tables");
    let merchant = format!("mr-merchant-{suffix}");
    let card = format!("mr-card-{suffix}");
    let redeem = format!("mr-redeem-{suffix}");
    let order = format!("mr-order-{suffix}");
    let refund = format!("mr-refund-{suffix}");
    let review = format!("mr-review-{suffix}");
    let release = format!("mr-release-{suffix}");
    let service = format!("mr-service-{suffix}");
    let recon = format!("mr-recon-{suffix}");

    let setup = vec![
        format!("INSERT INTO admin.g14_merchant VALUES ('{merchant}','迁移商户','active','****1234',1700000000000)"),
        format!("INSERT INTO admin.g14_card VALUES ('{card}','{merchant}','迁移券',1000,'active',1700000000100)"),
        format!("INSERT INTO admin.g14_order VALUES ('{order}','{merchant}','in-{suffix}','ex-{suffix}',5000,'CNY','paid',1700000000200)"),
        // 旧订单在 commerce_orders 里已有真实 actor 时，核销映射要回填该 actor。
        format!("INSERT INTO commerce_orders (id,business_key,actor_id,payee_id,quote_ref,amount_minor,currency,status,created_at,updated_at) VALUES ('{order}','legacy-order-{suffix}','buyer','{merchant}','ex-{suffix}',5000,'CNY','paid',1700000000200,1700000000200)"),
        format!("INSERT INTO admin.g14_card_redeem VALUES ('{redeem}','{card}','{order}',1000,1700000000300)"),
        format!("INSERT INTO admin.g14_refund VALUES ('{refund}','{order}',5000,'approved','旧已批退款','old-fin','old-root',NULL,'idem-{suffix}',1700000000400,1700000000500)"),
        format!("INSERT INTO admin.g14_review_item (id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at,idem) VALUES ('{review}','content','post_1','v1','rule-1','approved','old-mod','old-root','ok',1700000000600,1700000000700,'ridem-{suffix}')"),
        format!("INSERT INTO admin.g14_mini_release VALUES ('{release}','app_old','1.0.0','published','old-pub','old-pub','sig', 'midem-{suffix}',1700000000800,1700000000900)"),
        format!("INSERT INTO admin.g14_service_config VALUES ('{service}','旧服务','tools','[]',1,'vault://old',1,1700000001000,'old-ops')"),
        format!("INSERT INTO admin.g14_recon_diff VALUES ('{recon}','batch-{suffix}','ex-{suffix}','order','{order}',100,'diff','resolved',1700000001100,'old-fin')"),
    ];
    for sql in setup {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql.as_str()))
            .execute(&mut *tx)
            .await
            .expect("seed legacy row");
    }

    // 1) 先执行历史 0006（原样，不可改写）：DROP 旧表并留下旧 bug 痕迹。
    tx.execute(MIGRATION_0006)
        .await
        .expect("execute historical 0006 migration");
    let legacy_tables = one_i64(
        &mut tx,
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='admin' AND table_name IN ('g14_merchant','g14_card','g14_card_redeem','g14_order','g14_refund','g14_review_item','g14_mini_release','g14_service_config','g14_recon_diff')".to_string(),
    )
    .await;
    assert_eq!(
        legacy_tables, 0,
        "历史 0006 必须 DROP 全部 9 张旧 admin 平行表"
    );
    let old_refund =
        sqlx::query("SELECT state,apply_ref FROM commerce_refund_requests WHERE id=$1")
            .bind(&refund)
            .fetch_one(&mut *tx)
            .await
            .expect("legacy refund row after old 0006");
    assert_eq!(old_refund.get::<String, _>("state"), "approved");
    assert_eq!(old_refund.get::<String, _>("apply_ref"), "migrated");

    // CI 共享库已经应用过 0008；本事务内先剥离 0008 的列/表，把结构退回到
    // “已应用旧 0006、尚未应用 0008”的升级前状态，再重放 0008 验证真实升级效果。
    for sql in [
        "DROP TABLE IF EXISTS publishing.mini_app",
        "ALTER TABLE publishing.mini_release DROP COLUMN IF EXISTS manifest_digest, DROP COLUMN IF EXISTS package_url",
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&mut *tx)
            .await
            .expect("rewind 0008 artifacts to pre-upgrade state");
    }
    let pre_meta_ready = one_i64(
        &mut tx,
        "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema='publishing' AND table_name='mini_release' AND column_name IN ('manifest_digest','package_url')".to_string(),
    )
    .await;
    assert_eq!(pre_meta_ready, 0, "升级前必须没有 0008 的真实元数据列");

    // 2) 前向 0008：修正旧库已写入的伪 apply_ref，不重建旧表。
    tx.execute(MIGRATION_0008)
        .await
        .expect("execute forward 0008 migration");
    let refund_row =
        sqlx::query("SELECT state,apply_ref FROM commerce_refund_requests WHERE id=$1")
            .bind(&refund)
            .fetch_one(&mut *tx)
            .await
            .expect("legacy refund row after 0008");
    assert_eq!(refund_row.get::<String, _>("state"), "migration_hold");
    assert_eq!(refund_row.get::<String, _>("apply_ref"), "");
    let fake_migrated = one_i64(
        &mut tx,
        format!("SELECT COUNT(*) FROM commerce_refund_requests WHERE id='{refund}' AND apply_ref='migrated'"),
    )
    .await;
    assert_eq!(fake_migrated, 0);
    let legacy_tables_after = one_i64(
        &mut tx,
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='admin' AND table_name IN ('g14_merchant','g14_card','g14_card_redeem','g14_order','g14_refund','g14_review_item','g14_mini_release','g14_service_config','g14_recon_diff')".to_string(),
    )
    .await;
    assert_eq!(legacy_tables_after, 0, "前向迁移不得重建旧 admin 表");
    let meta_ready = one_i64(
        &mut tx,
        "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema='publishing' AND table_name='mini_release' AND column_name IN ('manifest_digest','package_url')".to_string(),
    )
    .await;
    assert_eq!(
        meta_ready, 2,
        "0008 必须补真实 manifest_digest/package_url 列"
    );
    let mini_app_table = one_i64(
        &mut tx,
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='publishing' AND table_name='mini_app'".to_string(),
    )
    .await;
    assert_eq!(mini_app_table, 1);
    // 旧 0006 已 DROP card_redeem，0008 不伪装已恢复；映射能力见下一测试。
    let dropped_redeem = one_i64(
        &mut tx,
        format!("SELECT COUNT(*) FROM commerce_redemptions WHERE id='{redeem}'"),
    )
    .await;
    assert_eq!(dropped_redeem, 0);

    tx.rollback().await.expect("rollback rehearsal");
}

/// 若旧 card_redeem 表仍保留（有升级前备份恢复/未跑旧 0006 的库），前向 0008 可
/// 确定性映射到 commerce_redemptions；这是可选补救路径，不伪造已丢失数据。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_forward_0008_maps_preserved_legacy_redeem() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let pool = sqlx::PgPool::connect(&url)
        .await
        .expect("postgres async pool");
    let mut tx = pool.begin().await.expect("begin tx");
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos()
        .to_string();
    tx.execute(OLD_SCHEMA).await.expect("legacy schema");
    let merchant = format!("mr8-merchant-{suffix}");
    let card = format!("mr8-card-{suffix}");
    let order = format!("mr8-order-{suffix}");
    let redeem = format!("mr8-redeem-{suffix}");
    let setup = vec![
        format!("INSERT INTO admin.g14_merchant VALUES ('{merchant}','迁移商户','active','****',1700000000000)"),
        format!("INSERT INTO admin.g14_card VALUES ('{card}','{merchant}','迁移券',1000,'active',1700000000100)"),
        format!("INSERT INTO admin.g14_order VALUES ('{order}','{merchant}','in-{suffix}','ex-{suffix}',5000,'CNY','paid',1700000000200)"),
        format!("INSERT INTO commerce_orders (id,business_key,actor_id,payee_id,quote_ref,amount_minor,currency,status,created_at,updated_at) VALUES ('{order}','legacy8-order-{suffix}','buyer','{merchant}','ex-{suffix}',5000,'CNY','paid',1700000000200,1700000000200)"),
        format!("INSERT INTO commerce_entitlements (id,business_key,issuer_id,owner_id,kind,rule_issuer,rule_kind,rule_version,status,valid_from,valid_to,payload_json,issued_at,redeemed_at) VALUES ('{card}','legacy8-card-{suffix}','{merchant}',NULL,'coupon','{merchant}','coupon',1,'active',1700000000100,1700000000100,'{{}}',1700000000100,NULL)"),
        format!("INSERT INTO admin.g14_card_redeem VALUES ('{redeem}','{card}','{order}',1000,1700000000300)"),
    ];
    for sql in setup {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql.as_str()))
            .execute(&mut *tx)
            .await
            .expect("seed 0008 redeem row");
    }
    tx.execute(MIGRATION_0008).await.expect("execute 0008");
    let row = sqlx::query("SELECT business_key,entitlement_id,actor_id,token_hash,redeemed_at FROM commerce_redemptions WHERE id=$1")
        .bind(&redeem)
        .fetch_one(&mut *tx)
        .await
        .expect("preserved legacy redeem must map in 0008");
    assert_eq!(row.get::<String, _>("entitlement_id"), card);
    assert_eq!(row.get::<String, _>("actor_id"), "buyer");
    assert_eq!(row.get::<i64, _>("redeemed_at"), 1_700_000_000_300);
    tx.rollback().await.expect("rollback");
}
