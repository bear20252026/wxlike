//! #684 Stage 3B-3f：discovery 持久事实 PG 仓储（`PgDiscoveryFactStore`，迁移 M038）真实取证。
//!
//! 与 `server/tests/postgres_catalog_pg.rs` 同一约定：有 `WXLIKE_TEST_PG_URL` 就连真实
//! PG 跑，没设置就开头 return 跳过（**不使用 `#[ignore]`**）。CI 的 `pg-integration`
//! job 在 M038 迁移应用后经 `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现
//! 本二进制的 `postgres_` 族并真实执行（非跳过）。
//!
//! 覆盖（需求 1/3）：
//! 1. opt-in 授权 upsert（true→false）与 blocklist 增删查（actor/target 隔离过滤）；
//! 2. geo report 写入与按 target 倒序读取；
//! 3. 联系人名片 put/get/按用户列举/revoke；
//! 4. 重启可读：drop 连接池后重新 `PgDiscoveryFactStore::open`，四类事实均在。
//!
//! 种子与断言直接走 `wxlike_discovery::backends::PgDiscoveryFactStore`（与 server
//! 组合根 `discover_mount/discovery/mod.rs` 同一条 PG 路径），不经过 HTTP。
//! 外键 → `public.identity_user(user_id) ON DELETE CASCADE`，清理靠删种子用户；
//! geo_reports 无外键，按测试前缀显式删除。

use std::sync::atomic::{AtomicU64, Ordering};

use sqlx::PgPool;
use wxlike_discovery::backends::PgDiscoveryFactStore;
use wxlike_discovery::contact_qr::{ContactCardRecord, ContactCardStore};
use wxlike_discovery::geo::{DiscoveryFactStore, ReportRecord};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_suffix() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos() as u64;
    nanos.wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64
}

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

async fn connect_pool(url: &str) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect(url)
        .await
        .expect("connect test PG pool")
}

/// M038 外键 actor/target/user → identity_user(user_id)，测试先种用户；清理靠级联。
async fn seed_user(pool: &PgPool, user: &str) {
    sqlx::query(
        "INSERT INTO identity_user (user_id, name, pw_hash, created_at) \
         VALUES ($1, $2, 'pg-test-pw', 0) ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(user)
    .bind(format!("pgdisc-{user}"))
    .execute(pool)
    .await
    .expect("seed identity_user");
}

async fn cleanup_user(pool: &PgPool, user: &str) {
    // geo_reports 无外键，先按前缀删；其余三表随 identity_user 级联删除。
    let _ =
        sqlx::query("DELETE FROM discovery_geo_reports WHERE reporter LIKE $1 OR target LIKE $1")
            .bind(format!("{user}%"))
            .execute(pool)
            .await;
    let _ = sqlx::query("DELETE FROM identity_user WHERE user_id = $1")
        .bind(user)
        .execute(pool)
        .await;
}

// 1) opt-in upsert + blocklist 增删 + report 写入/读取。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_discovery_opt_in_blocklist_and_report_crud() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = PgDiscoveryFactStore::open(&url)
        .await
        .expect("open PgDiscoveryFactStore");
    let suffix = unique_suffix();
    let actor = format!("pgdisc_fa_{suffix}");
    let target = format!("pgdisc_ft_{suffix}");
    seed_user(&pool, &actor).await;
    seed_user(&pool, &target).await;
    let now = now_ms();

    // opt-in：默认无记录为 false；显式 true 后可读；再 upsert false。
    assert!(!store.is_opted_in(&actor).await.expect("opt-in read"));
    store
        .set_opt_in(&actor, true, now)
        .await
        .expect("opt-in on");
    assert!(store.is_opted_in(&actor).await.expect("opt-in read"));
    store
        .set_opt_in(&actor, false, now + 1)
        .await
        .expect("opt-in off");
    assert!(!store.is_opted_in(&actor).await.expect("opt-in read false"));

    // blocklist：增 → 全局列表含本对；删 → 不含（共享测试库只按本测前缀过滤）。
    store
        .block_add(&actor, &target, now)
        .await
        .expect("block add");
    let all = store.block_list().await.expect("block list");
    assert!(
        all.iter().any(|(a, t)| a == &actor && t == &target),
        "block pair must be listed"
    );
    store
        .block_remove(&actor, &target)
        .await
        .expect("block remove");
    let all = store.block_list().await.expect("block list after remove");
    assert!(
        !all.iter().any(|(a, t)| a == &actor && t == &target),
        "block pair must be removed"
    );

    // report：写入后按 target 倒序可读，字段原样回传。
    let record = ReportRecord {
        reporter: actor.clone(),
        target: target.clone(),
        reason: "repeated harassment".to_string(),
        reported_at_ms: now,
    };
    let saved = store.report_add(record).await.expect("report add");
    assert_eq!(saved.reason, "repeated harassment");
    let reports = store
        .reports_for(&target)
        .await
        .expect("reports for target");
    assert!(
        reports
            .iter()
            .any(|r| r.reporter == actor && r.reason == "repeated harassment"),
        "report must be queryable by target"
    );

    cleanup_user(&pool, &actor).await;
    cleanup_user(&pool, &target).await;
}

// 2) 联系人名片 put/get/列举/revoke。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_discovery_contact_card_put_get_list_and_revoke() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = PgDiscoveryFactStore::open(&url)
        .await
        .expect("open PgDiscoveryFactStore");
    let suffix = unique_suffix();
    let user = format!("pgdisc_c_{suffix}");
    seed_user(&pool, &user).await;
    let now = now_ms();
    let key = format!("card-{suffix}");
    let card = ContactCardRecord {
        card_id: format!("cid-{suffix}"),
        user_id: user.clone(),
        expires_at_ms: now + 3_600_000,
        revoked: false,
        created_at_ms: now,
    };

    store.card_put(&key, card.clone()).await.expect("card put");
    let got = store
        .card_get(&key)
        .await
        .expect("card get")
        .expect("card row");
    assert_eq!(got.card_id, card.card_id);
    assert_eq!(got.user_id, user);
    assert!(!got.revoked);

    let by_user = store.cards_by_user(&user).await.expect("cards by user");
    assert!(by_user
        .iter()
        .any(|(k, c)| k == &key && c.card_id == card.card_id));

    store.card_revoke(&key).await.expect("card revoke");
    let revoked = store
        .card_get(&key)
        .await
        .expect("card get after revoke")
        .expect("row");
    assert!(revoked.revoked, "revoke must flip flag");

    cleanup_user(&pool, &user).await;
}

// 3) 重启可读：drop 连接池后重开，四类事实持久化。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_discovery_facts_survive_reopen() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let suffix = unique_suffix();
    let actor = format!("pgdisc_r_{suffix}");
    let target = format!("pgdisc_rt_{suffix}");
    let card_user = format!("pgdisc_rc_{suffix}");
    seed_user(&pool, &actor).await;
    seed_user(&pool, &target).await;
    seed_user(&pool, &card_user).await;
    let now = now_ms();
    let card_key = format!("card-restart-{suffix}");

    {
        let store = PgDiscoveryFactStore::open(&url).await.expect("open store");
        store.set_opt_in(&actor, true, now).await.expect("opt-in");
        store.block_add(&actor, &target, now).await.expect("block");
        store
            .report_add(ReportRecord {
                reporter: actor.clone(),
                target: target.clone(),
                reason: "spam".to_string(),
                reported_at_ms: now,
            })
            .await
            .expect("report");
        store
            .card_put(
                &card_key,
                ContactCardRecord {
                    card_id: format!("cid-restart-{suffix}"),
                    user_id: card_user.clone(),
                    expires_at_ms: now + 3_600_000,
                    revoked: false,
                    created_at_ms: now,
                },
            )
            .await
            .expect("card");
    }
    // 块结束 drop store（连接池关闭），模拟进程重启。

    let reopened = PgDiscoveryFactStore::open(&url)
        .await
        .expect("reopen store");
    assert!(reopened
        .is_opted_in(&actor)
        .await
        .expect("opt-in after restart"));
    let blocks = reopened
        .block_list()
        .await
        .expect("block list after restart");
    assert!(blocks.iter().any(|(a, t)| a == &actor && t == &target));
    let reports = reopened
        .reports_for(&target)
        .await
        .expect("reports after restart");
    assert!(reports.iter().any(|r| r.reason == "spam"));
    let card = reopened
        .card_get(&card_key)
        .await
        .expect("card after restart")
        .expect("card row");
    assert_eq!(card.user_id, card_user);

    cleanup_user(&pool, &actor).await;
    cleanup_user(&pool, &target).await;
    cleanup_user(&pool, &card_user).await;
}
