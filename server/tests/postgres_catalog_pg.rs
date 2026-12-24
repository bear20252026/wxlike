//! #684 Stage 3B-3e：服务目录订单/报价/幂等原生 PG 仓储（`PgOrderStore`）真实取证。
//!
//! 与 `server/tests/pg_security_keys.rs` 同一约定：有 `WXLIKE_TEST_PG_URL` 就连真实
//! PG 跑，没设置就开头 return 跳过（**不使用 `#[ignore]`**）。CI 的 `pg-integration`
//! job 在 M036 迁移应用后经 `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现
//! 本二进制的 `postgres_` 族并真实执行（非跳过）。
//!
//! 覆盖（需求 4）：
//! 1. 报价写入/读取/过期清扫（`insert_quote`/`get_quote`/`purge_expired`）；
//! 2. 订单状态机覆盖写（Created→Paid、events 追加）、`find_order_by_quote` 与
//!    `list_orders` 的 actor 隔离/倒序；
//! 3. 幂等并发唯一赢：8 个并发 `reserve_idem` 同键同参恰好 1 个 `Ok(None)`，
//!    其余 7 个 Conflict；定稿后重放 `Ok(Some(order_id))`、换参 Conflict、abort 后可重占；
//! 4. 重启可读：drop 连接池后重新 `PgOrderStore::open`，报价/订单/幂等定稿均在。
//!
//! 种子与断言直接走 `wxlike_service_catalog::store_pg::PgOrderStore`（与 server
//! 组合根 `discover_mount/catalog.rs` 同一条 PG 路径），不经过 HTTP。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use sqlx::PgPool;
use wxlike_service_catalog::order::OrderEvent;
use wxlike_service_catalog::{
    Order, OrderState, OrderStore, PgOrderStore, Quote, ServiceErrorCode, ServiceType,
};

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
        .max_connections(10)
        .connect(url)
        .await
        .expect("connect test PG pool")
}

/// M036 外键 actor → identity_user(user_id)，测试先种用户；清理靠 ON DELETE CASCADE。
async fn seed_user(pool: &PgPool, user: &str) {
    sqlx::query(
        "INSERT INTO identity_user (user_id, name, pw_hash, created_at) \
         VALUES ($1, $2, 'pg-test-pw', 0) ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(user)
    .bind(format!("pgcat-{user}"))
    .execute(pool)
    .await
    .expect("seed identity_user");
}

/// 幂等记录无外键，按 `user:` 前缀显式清理；订单/报价由 identity_user 级联删除。
async fn cleanup_user(pool: &PgPool, user: &str) {
    let _ = sqlx::query("DELETE FROM catalog_idem_records WHERE idem_key LIKE $1")
        .bind(format!("{user}:%"))
        .execute(pool)
        .await;
    let _ = sqlx::query("DELETE FROM identity_user WHERE user_id = $1")
        .bind(user)
        .execute(pool)
        .await;
}

fn sample_quote(user: &str, quote_id: &str, now: i64, expires_at: i64) -> Quote {
    Quote {
        quote_id: quote_id.to_string(),
        actor: user.to_string(),
        service_id: "svc-retail-test".to_string(),
        kind: ServiceType::Retail,
        provider: "sandbox".to_string(),
        region: "CN".to_string(),
        params: serde_json::json!({ "sku": "pg-catalog-1", "qty": 1 }),
        quantity: 1,
        amount_minor: 19900,
        currency: "CNY".to_string(),
        terms_version: "terms-v1".to_string(),
        card_revision: 3,
        created_at_ms: now,
        expires_at_ms: expires_at,
    }
}

fn sample_order(user: &str, order_id: &str, quote_id: &str, now: i64, state: OrderState) -> Order {
    Order {
        order_id: order_id.to_string(),
        actor: user.to_string(),
        quote_id: quote_id.to_string(),
        service_id: "svc-retail-test".to_string(),
        kind: ServiceType::Retail,
        provider: "sandbox".to_string(),
        provider_order_id: String::new(),
        amount_minor: 19900,
        currency: "CNY".to_string(),
        state,
        receipt: None,
        payment_id: None,
        refund: None,
        support_ticket: None,
        events: vec![OrderEvent { state, at_ms: now }],
        created_at_ms: now,
        updated_at_ms: now,
    }
}

// 1) 报价写入/读取/过期清扫。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_catalog_quote_insert_get_and_expiry_purge() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = PgOrderStore::open(&url).await.expect("open PgOrderStore");
    let suffix = unique_suffix();
    let user = format!("pgcat_q_{suffix}");
    seed_user(&pool, &user).await;

    let quote_id = format!("q-{suffix}");
    let now = now_ms();
    let quote = sample_quote(&user, &quote_id, now, now + 3_600_000);
    store.insert_quote(&quote).await.expect("insert quote");

    let got = store.get_quote(&quote_id).await.expect("get quote");
    assert_eq!(got.quote_id, quote_id);
    assert_eq!(got.actor, user);
    assert_eq!(got.kind, ServiceType::Retail);
    assert_eq!(got.amount_minor, 19900);
    assert_eq!(got.card_revision, 3);
    assert_eq!(got.params["sku"], "pg-catalog-1");

    // 当前时刻报价未过期：purge 不影响它（行数不做全局精确断言，共享测试库可能有他测数据）。
    store.purge_expired(now).await;
    assert!(
        store.get_quote(&quote_id).await.is_ok(),
        "future quote must survive purge"
    );

    // 远未来 cutoff 清扫全部过期报价（含本报价），随后读取必须 Expired。
    store.purge_expired(i64::MAX / 2).await;
    let err = store
        .get_quote(&quote_id)
        .await
        .expect_err("expired quote must be gone");
    assert_eq!(err.code(), ServiceErrorCode::Expired);

    cleanup_user(&pool, &user).await;
}

// 2) 订单状态机覆盖写 + find/list 语义。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_catalog_order_state_machine_find_and_list() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = PgOrderStore::open(&url).await.expect("open PgOrderStore");
    let suffix = unique_suffix();
    let user = format!("pgcat_o_{suffix}");
    seed_user(&pool, &user).await;

    let quote_id = format!("q-{suffix}");
    let order_id = format!("o-{suffix}");
    let now = now_ms();
    let mut order = sample_order(&user, &order_id, &quote_id, now, OrderState::Created);
    store.save_order(&order).await.expect("save created order");

    let got = store
        .get_order(&order_id)
        .await
        .expect("get order")
        .expect("order row");
    assert_eq!(got.state, OrderState::Created);
    assert_eq!(got.events.len(), 1);

    // 状态机覆盖写：Created → Paid，events 追加历史，updated_at 前进。
    order.state = OrderState::Paid;
    order.events.push(OrderEvent {
        state: OrderState::Paid,
        at_ms: now + 1,
    });
    order.updated_at_ms = now + 1;
    store.save_order(&order).await.expect("save paid order");

    let got = store
        .get_order(&order_id)
        .await
        .expect("get order")
        .expect("order row");
    assert_eq!(got.state, OrderState::Paid);
    assert_eq!(got.events.len(), 2);
    assert_eq!(got.events[1].state, OrderState::Paid);

    // find_order_by_quote：actor + quote_id 命中。
    let found = store
        .find_order_by_quote(&user, &quote_id)
        .await
        .expect("find by quote")
        .expect("order for quote");
    assert_eq!(found.order_id, order_id);

    // list_orders：actor 隔离，且包含本单。
    let list = store.list_orders(&user).await.expect("list orders");
    assert!(list.iter().any(|o| o.order_id == order_id));
    let other = store
        .list_orders(&format!("pgcat_other_{suffix}"))
        .await
        .expect("list other actor");
    assert!(
        other.is_empty(),
        "actor isolation must hide other users' orders"
    );

    cleanup_user(&pool, &user).await;
}

// 3) 幂等并发唯一赢 + 定稿重放 + 换参冲突 + abort 重占。
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn postgres_catalog_idem_concurrent_unique_win_and_replay() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let store: Arc<PgOrderStore> = PgOrderStore::open(&url).await.expect("open PgOrderStore");
    let suffix = unique_suffix();
    let user = format!("pgcat_i_{suffix}");
    seed_user(&pool, &user).await;

    let key = format!("{user}:idem");
    let hash = format!("hash-{suffix}");

    // 8 个并发 reserve：主键唯一约束保证恰好一个赢家。
    let mut handles = Vec::new();
    for _ in 0..8 {
        let store = store.clone();
        let key = key.clone();
        let hash = hash.clone();
        handles.push(tokio::spawn(async move {
            store.reserve_idem(&key, &hash).await
        }));
    }
    let mut winners = 0u32;
    let mut conflicts = 0u32;
    let mut replays = 0u32;
    for handle in handles {
        match handle.await.expect("reserve task joined") {
            Ok(None) => winners += 1,
            Ok(Some(_)) => replays += 1,
            Err(err) => {
                assert_eq!(
                    err.code(),
                    ServiceErrorCode::Conflict,
                    "loser must be Conflict"
                );
                conflicts += 1;
            }
        }
    }
    assert_eq!(winners, 1, "exactly one concurrent reserve wins");
    assert_eq!(replays, 0, "no winner has committed yet");
    assert_eq!(conflicts, 7, "seven in-flight same-key reserves conflict");

    // 赢家定稿后，同键同参重放返回定稿订单 id。
    let order_id = format!("o-{suffix}");
    store
        .commit_idem(&key, &hash, &order_id)
        .await
        .expect("commit idem");
    let replay = store
        .reserve_idem(&key, &hash)
        .await
        .expect("replay reserve");
    assert_eq!(replay, Some(order_id.clone()));

    // 同键换请求哈希 → Conflict（防键复用）。
    let mismatch = store
        .reserve_idem(&key, "different-request-hash")
        .await
        .expect_err("hash mismatch must conflict");
    assert_eq!(mismatch.code(), ServiceErrorCode::Conflict);

    // abort 幂等删除后，同键可重新占坑（None）。
    store.abort_idem(&key).await.expect("abort idem");
    let re_reserved = store
        .reserve_idem(&key, &hash)
        .await
        .expect("re-reserve after abort");
    assert_eq!(re_reserved, None);

    cleanup_user(&pool, &user).await;
}

// 4) 重启可读：关闭连接池后重新打开，报价/订单/幂等定稿均持久化。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_catalog_restart_readable_after_reopen() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool = connect_pool(&url).await;
    let suffix = unique_suffix();
    let user = format!("pgcat_r_{suffix}");
    seed_user(&pool, &user).await;

    let quote_id = format!("q-{suffix}");
    let order_id = format!("o-{suffix}");
    let key = format!("{user}:idem");
    let hash = format!("hash-{suffix}");
    let now = now_ms();

    {
        let store = PgOrderStore::open(&url).await.expect("open PgOrderStore");
        let quote = sample_quote(&user, &quote_id, now, now + 3_600_000);
        store.insert_quote(&quote).await.expect("insert quote");
        let order = sample_order(&user, &order_id, &quote_id, now, OrderState::Paid);
        store.save_order(&order).await.expect("save order");
        store.reserve_idem(&key, &hash).await.expect("reserve idem");
        store
            .commit_idem(&key, &hash, &order_id)
            .await
            .expect("commit idem");
    }
    // 块结束 drop store（连接池关闭），模拟进程重启。

    let reopened = PgOrderStore::open(&url).await.expect("reopen PgOrderStore");
    let quote = reopened
        .get_quote(&quote_id)
        .await
        .expect("quote survives restart");
    assert_eq!(quote.amount_minor, 19900);
    assert_eq!(quote.kind, ServiceType::Retail);

    let order = reopened
        .get_order(&order_id)
        .await
        .expect("order query")
        .expect("order survives restart");
    assert_eq!(order.state, OrderState::Paid);
    assert_eq!(order.events.len(), 1);

    let replay = reopened
        .reserve_idem(&key, &hash)
        .await
        .expect("idem replay after restart");
    assert_eq!(replay, Some(order_id));

    cleanup_user(&pool, &user).await;
}
