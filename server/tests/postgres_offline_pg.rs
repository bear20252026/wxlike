//! #684 3B-3b：`PgOfflineStore`（服务端 PG 离线消息队列）真实 PostgreSQL 集成测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用 M033
//! `offline_message` 迁移与 M011 `identity_user`）；缺失时 early-return，**不使用
//! `#[ignore]`**。测试函数统一 `postgres_` 前缀，由
//! `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现
//! （扫描 `server/tests/*.rs` 中的 `fn postgres_`，`cargo test --test <bin> -- postgres_`）。
//!
//! 语义对齐 `crates/net/src/offline.rs` 的 SQLite `SqliteOffline`，覆盖：
//! 1. enqueue / claim 列表（FIFO）/ ack 删除 / depth 未读数 / claim 不删行；
//! 2. 设备隔离（any-device NULL 行 + 指定设备行，不串其它设备）；
//! 3. 并发 claim（多 tokio 任务 + `FOR UPDATE SKIP LOCKED`）无重复；
//! 4. 幂等/重放（错误 token ack/release 0 行、重复 ack 不报错）；
//! 5. TTL 租约过期后可被新 claimant 重领，旧 token 失效；
//! 6. 全局容量预算拒绝 + 消费后恢复；
//! 7. rollback/错误路径（FK 违反回滚不留行、不存在 id 的 ack/release 幂等 no-op）；
//! 8. 每用户容量裁剪保留最新 N 行；
//! 9. 分页 claim 顺序。
//!
//! 每个用例使用进程 id + 纳秒唯一 user 前缀，互不碰撞；结束时删除 identity_user
//! （`offline_message` 经 `ON DELETE CASCADE` 连带清理）。预算用例需清空全表做全局
//! 计数隔离，依赖 pg_platform_tests 的 `--test-threads=1` 串行执行（同二进制内
//! 其它用例不依赖全局预算）。

use sqlx::PgPool;
use wxlike_net::offline::{OfflineLimits, OfflineStore};
use wxlike_net::offline_pg::PgOfflineStore;

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

async fn connect_pool(url: &str) -> PgPool {
    PgPool::connect(url).await.expect("connect pg pool")
}

fn unique_user(tag: &str) -> String {
    format!(
        "pgof-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    )
}

/// 播种 FK 父行（M011 identity_user；offline_message.user_id 外键 ON DELETE CASCADE）。
async fn seed_user(pool: &PgPool, user: &str) {
    sqlx::query(
        "INSERT INTO identity_user (user_id, name, pw_hash, created_at) \
         VALUES ($1, $2, 'pg-test-pw', 0) \
         ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(user)
    .bind(format!("pgoffline-{user}"))
    .execute(pool)
    .await
    .expect("seed identity_user");
}

async fn cleanup_user(pool: &PgPool, user: &str) {
    // 级联删除 offline_message；best-effort，不掩盖用例本身的断言失败。
    let _ = sqlx::query("DELETE FROM identity_user WHERE user_id = $1")
        .bind(user)
        .execute(pool)
        .await;
}

fn frame_byte(i: u8) -> Vec<u8> {
    vec![b'f', i]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_enqueue_claim_ack_depth_fifo() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("a");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    store
        .enqueue(&user, None, frame_byte(0))
        .await
        .expect("enqueue 0");
    store
        .enqueue(&user, None, frame_byte(1))
        .await
        .expect("enqueue 1");
    store
        .enqueue(&user, None, frame_byte(2))
        .await
        .expect("enqueue 2");
    assert_eq!(
        store.depth(&user).await.expect("depth"),
        3,
        "入队 3 条未读数=3"
    );

    // claim 是“列表”入口：最老优先，一次取 2 条；claim 不删除行，depth 不变。
    let first = store.claim(&user, None, 2).await.expect("claim 2");
    assert_eq!(first.len(), 2, "limit=2 返回 2 条");
    assert_eq!(first[0].frame, frame_byte(0), "FIFO 第一条");
    assert_eq!(first[1].frame, frame_byte(1), "FIFO 第二条");
    assert_eq!(
        first[0].claim_token, first[1].claim_token,
        "同批共享 claim token"
    );
    assert_eq!(
        store.depth(&user).await.expect("depth after claim"),
        3,
        "claim 不删行"
    );

    // ack 第一条 → 物理删除，depth 2。
    store
        .ack(first[0].id, &first[0].claim_token)
        .await
        .expect("ack m0");
    assert_eq!(store.depth(&user).await.expect("depth after ack"), 2);

    // 第二条仍被首批 token 租约持有（未过期），新 claim 只拿到未租约的第三条。
    let second = store.claim(&user, None, 10).await.expect("claim remaining");
    assert_eq!(second.len(), 1, "被租约的 m1 不重复领取");
    assert_eq!(second[0].frame, frame_byte(2), "剩余最老是 m2");

    store
        .ack(first[1].id, &first[1].claim_token)
        .await
        .expect("ack m1");
    store
        .ack(second[0].id, &second[0].claim_token)
        .await
        .expect("ack m2");
    assert_eq!(
        store.depth(&user).await.expect("depth final"),
        0,
        "全部 ack 后清空"
    );

    cleanup_user(&pool, &user).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_device_isolation() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("b");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    // any-device(NULL) 一条、phone 一条、tablet 一条。
    store
        .enqueue(&user, None, frame_byte(0))
        .await
        .expect("enqueue any");
    store
        .enqueue(&user, Some("phone"), frame_byte(1))
        .await
        .expect("enqueue phone");
    store
        .enqueue(&user, Some("tablet"), frame_byte(2))
        .await
        .expect("enqueue tablet");

    // phone  claimant 可见 any-device(NULL) + phone 专属，但绝不可见 tablet。
    let phone = store
        .claim(&user, Some("phone"), 10)
        .await
        .expect("claim phone");
    let phone_frames: Vec<Vec<u8>> = phone.iter().map(|f| f.frame.clone()).collect();
    assert_eq!(phone.len(), 2, "phone 领取 any + phone 共 2 条");
    assert!(phone_frames.contains(&frame_byte(0)));
    assert!(phone_frames.contains(&frame_byte(1)));
    assert!(
        !phone_frames.contains(&frame_byte(2)),
        "不得串到 tablet 设备"
    );
    for f in &phone {
        store
            .ack(f.id, &f.claim_token)
            .await
            .expect("ack phone batch");
    }

    // tablet  claimant 只拿到 tablet（any 已被 ack）。
    let tablet = store
        .claim(&user, Some("tablet"), 10)
        .await
        .expect("claim tablet");
    assert_eq!(tablet.len(), 1);
    assert_eq!(tablet[0].frame, frame_byte(2));
    store
        .ack(tablet[0].id, &tablet[0].claim_token)
        .await
        .expect("ack tablet");

    // 无设备 claimant（device=None → 绑定空串）只拿 NULL 行；当前已无 NULL 行。
    let none = store.claim(&user, None, 10).await.expect("claim none");
    assert!(none.is_empty(), "device=None 不匹配具体设备行");

    cleanup_user(&pool, &user).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_concurrent_claim_no_duplicate() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("c");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    const N: usize = 20;
    for i in 0..N {
        store
            .enqueue(&user, None, frame_byte(i as u8))
            .await
            .expect("enqueue");
    }

    // 8 个 tokio 任务并发 claim（每轮 limit=3，循环到空），SKIP LOCKED 保证不重复。
    let mut handles = Vec::new();
    for _ in 0..8 {
        let store = store.clone();
        let user = user.clone();
        handles.push(tokio::spawn(async move {
            let mut ids = Vec::new();
            loop {
                let batch = store.claim(&user, None, 3).await.expect("concurrent claim");
                if batch.is_empty() {
                    break;
                }
                for f in batch {
                    ids.push(f.id);
                }
            }
            ids
        }));
    }

    let mut all = Vec::new();
    for h in handles {
        all.extend(h.await.expect("join claim task"));
    }
    assert_eq!(all.len(), N, "20 行全部被 claim 一次（实际 {}）", all.len());
    let mut dedup = all.clone();
    dedup.sort_unstable();
    dedup.dedup();
    assert_eq!(
        dedup.len(),
        N,
        "并发 claim 不得重复（SKIP LOCKED + lease CAS）"
    );

    cleanup_user(&pool, &user).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_idempotent_ack_release_and_stale_token() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("d");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    store
        .enqueue(&user, None, frame_byte(0))
        .await
        .expect("enqueue 0");
    store
        .enqueue(&user, None, frame_byte(1))
        .await
        .expect("enqueue 1");

    let batch = store.claim(&user, None, 10).await.expect("claim 2");
    assert_eq!(batch.len(), 2);
    let token = batch[0].claim_token.clone();

    // 错误 token 的 ack/release 都是 0 行 no-op，不影响 depth/租约。
    store
        .ack(batch[0].id, "wrong-token")
        .await
        .expect("wrong ack ok");
    store
        .release(batch[0].id, "wrong-token")
        .await
        .expect("wrong release ok");
    assert_eq!(store.depth(&user).await.expect("depth"), 2);

    // 首批 token 仍持有租约，新 claim 为空。
    assert!(store
        .claim(&user, None, 10)
        .await
        .expect("claim leased")
        .is_empty());

    // 正确 token release 后该行可被重领，且拿到新 token。
    store
        .release(batch[0].id, &token)
        .await
        .expect("release correct");
    let reclaimed = store.claim(&user, None, 10).await.expect("reclaim");
    assert_eq!(reclaimed.len(), 1);
    assert_eq!(reclaimed[0].id, batch[0].id);
    assert_ne!(reclaimed[0].claim_token, token, "重领必须换发新 token");

    // 新 token ack 第一行；第二行仍由旧 token 租约持有。
    store
        .ack(reclaimed[0].id, &reclaimed[0].claim_token)
        .await
        .expect("ack reclaimed");
    assert_eq!(store.depth(&user).await.expect("depth after ack first"), 1);

    // 第二行：错误 token ack 无效，正确 token ack 后删除；重复 ack 幂等不报错。
    store
        .ack(batch[1].id, "stale")
        .await
        .expect("stale ack no-op");
    store
        .ack(batch[1].id, &batch[1].claim_token)
        .await
        .expect("ack second");
    store
        .ack(batch[1].id, &batch[1].claim_token)
        .await
        .expect("repeat ack idempotent");
    assert_eq!(store.depth(&user).await.expect("depth final"), 0);

    cleanup_user(&pool, &user).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_lease_expiry_allows_reclaim_ttl() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("e");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    store
        .enqueue(&user, None, frame_byte(0))
        .await
        .expect("enqueue");
    let claimed = store.claim(&user, None, 1).await.expect("claim");
    assert_eq!(claimed.len(), 1);
    let old_id = claimed[0].id;
    let old_token = claimed[0].claim_token.clone();

    // 模拟 30s lease 到期（不真实 sleep）：claimed_until 置 0 即过期可重领。
    sqlx::query("UPDATE offline_message SET claimed_until = 0 WHERE id = $1")
        .bind(old_id)
        .execute(&pool)
        .await
        .expect("expire lease");

    let fresh = store
        .claim(&user, None, 1)
        .await
        .expect("reclaim after expiry");
    assert_eq!(fresh.len(), 1, "过期租约行可被新 claimant 领取");
    assert_eq!(fresh[0].id, old_id);
    assert_ne!(fresh[0].claim_token, old_token, "新 claimant 换发 token");

    // 旧 token 的 ack/release 在过期重领后影响 0 行（ownership 边界）。
    store.ack(old_id, &old_token).await.expect("old ack no-op");
    store
        .release(old_id, &old_token)
        .await
        .expect("old release no-op");
    assert_eq!(store.depth(&user).await.expect("depth still 1"), 1);

    store
        .ack(fresh[0].id, &fresh[0].claim_token)
        .await
        .expect("new token ack");
    assert_eq!(store.depth(&user).await.expect("depth 0"), 0);

    cleanup_user(&pool, &user).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_global_budget_rejects_and_recovers() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    // 全局预算跨用户计数：清空表做隔离（pg_platform_tests 以 --test-threads=1 串行）。
    sqlx::query("DELETE FROM offline_message")
        .execute(&pool)
        .await
        .expect("clear offline_message for budget isolation");

    let user_a = unique_user("fa");
    let user_b = unique_user("fb");
    let user_c = unique_user("fc");
    seed_user(&pool, &user_a).await;
    seed_user(&pool, &user_b).await;
    seed_user(&pool, &user_c).await;

    let limits = OfflineLimits {
        max_total_rows: 2,
        max_total_bytes: usize::MAX,
    };
    let store = PgOfflineStore::open_with_limits(&url, 10, limits)
        .await
        .expect("open budget store");

    store
        .enqueue(&user_a, None, frame_byte(0))
        .await
        .expect("a ok");
    store
        .enqueue(&user_b, None, frame_byte(1))
        .await
        .expect("b ok");
    let err = store
        .enqueue(&user_c, None, frame_byte(2))
        .await
        .expect_err("第三条超过全局行数预算必须拒绝");
    assert!(
        err.to_string().contains("budget exceeded"),
        "错误必须是预算超限: {err}"
    );
    assert_eq!(
        store.depth(&user_c).await.expect("c depth"),
        0,
        "被拒行不得落库"
    );

    // 消费掉 a（claim+ack）后预算释放，c 可入队。
    let drained = store.drain(&user_a).await.expect("drain a");
    assert_eq!(drained.len(), 1);
    store
        .enqueue(&user_c, None, frame_byte(2))
        .await
        .expect("c after consume");
    assert_eq!(store.depth(&user_c).await.expect("c depth"), 1);

    cleanup_user(&pool, &user_a).await;
    cleanup_user(&pool, &user_b).await;
    cleanup_user(&pool, &user_c).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_rollback_fk_error_and_idempotent_missing() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    // 未播种 identity_user 的用户触发 FK 违反；事务回滚，depth=0（不留半行）。
    let ghost = unique_user("ghost");
    let err = store
        .enqueue(&ghost, None, frame_byte(0))
        .await
        .expect_err("FK 违反必须报错");
    assert!(
        err.to_string().contains("foreign key"),
        "错误应指向外键约束: {err}"
    );
    assert_eq!(
        store.depth(&ghost).await.expect("ghost depth"),
        0,
        "回滚后无残留行"
    );

    // 不存在 id 的 ack/release 是幂等 no-op（与 SQLite 一致，不报错）。
    store
        .ack(999_999_999, "any-token")
        .await
        .expect("ack missing no-op");
    store
        .release(999_999_999, "any-token")
        .await
        .expect("release missing no-op");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_cap_keeps_newest_per_user() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("h");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open_with_limits(&url, 3, OfflineLimits::default())
        .await
        .expect("open cap store");

    for i in 0..5u8 {
        store
            .enqueue(&user, None, frame_byte(i))
            .await
            .expect("enqueue");
    }
    let drained = store.drain(&user).await.expect("drain");
    assert_eq!(drained.len(), 3, "每用户只保留最新 3 行");
    assert_eq!(drained[0], frame_byte(2), "最老保留行是 i=2");
    assert_eq!(drained[1], frame_byte(3));
    assert_eq!(drained[2], frame_byte(4), "最新行 i=4");

    cleanup_user(&pool, &user).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_offline_pagination_claim_order() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 离线队列测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let user = unique_user("i");
    seed_user(&pool, &user).await;
    let store = PgOfflineStore::open(&url, 5_000)
        .await
        .expect("open pg offline store");

    for i in 0..5u8 {
        store
            .enqueue(&user, None, frame_byte(i))
            .await
            .expect("enqueue");
    }

    let mut got = Vec::new();
    for _ in 0..3 {
        let batch = store.claim(&user, None, 2).await.expect("claim page");
        for f in &batch {
            got.push(f.frame[1]);
            store.ack(f.id, &f.claim_token).await.expect("ack page");
        }
    }
    assert_eq!(
        got,
        vec![0, 1, 2, 3, 4],
        "分页 claim 按 id FIFO 覆盖全部 5 行"
    );
    assert_eq!(store.depth(&user).await.expect("depth"), 0);

    cleanup_user(&pool, &user).await;
}
