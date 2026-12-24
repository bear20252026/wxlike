//! #684 3B-5：关系域原生 PostgreSQL 仓储集成测试（env-gated）。
//!
//! 仅当 `WXLIKE_TEST_PG_URL` 非空时连真实 PG；未设置时测试开头 early-return 跳过，
//! 不使用 `#[ignore]` / `#[allow]` 或 CI 容错开关。用例在共享已迁移 PG 库上跑
//! 原生异步 sqlx 仓储 [`wxlike_relations::PgRelationsRepo`]，唯一性 id 避免持久库
//! 重复运行互相干扰，结束按唯一 tag 清理。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_relations::{PgRelationsRepo, RelationsPgRepo};

/// 读取 PG DSN；空串视为未设置。
fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// 进程内唯一前缀，避免持久 PG 上重复运行互相干扰。
fn unique_tag(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{}-{nanos}", std::process::id())
}

fn now() -> i64 {
    wxlike_relations::now_ms()
}

/// 拉黑：幂等插入、方向敏感判定、列表顺序与取消拉黑。
#[tokio::test]
async fn postgres_block_insert_is_idempotent_and_directional() {
    let Some(url) = pg_url() else { return };
    let repo = PgRelationsRepo::open(&url)
        .await
        .expect("open relations pg repo");

    let a = unique_tag("block-a");
    let b = unique_tag("block-b");
    let t = now();

    assert_eq!(repo.insert_block(&a, &b, t).await.expect("insert a→b"), 1);
    // 重复拉黑幂等：0 行，不报错。
    assert_eq!(repo.insert_block(&a, &b, t).await.expect("reinsert a→b"), 0);
    assert!(repo.is_blocked(&a, &b).await.expect("is a→b"));
    assert!(!repo.is_blocked(&b, &a).await.expect("is b→a"));
    assert!(repo.blocked_either(&a, &b).await.expect("either"));
    assert_eq!(
        repo.blocked_ids(&a).await.expect("blocked ids"),
        vec![b.clone()]
    );
    assert_eq!(
        repo.blocked_ids(&b).await.expect("blocked ids reverse"),
        Vec::<String>::new()
    );

    assert_eq!(repo.delete_block(&a, &b).await.expect("delete a→b"), 1);
    assert!(!repo.is_blocked(&a, &b).await.expect("after delete blocked"));

    // 清理兜底。
    let _ = repo.delete_block(&a, &b).await;
}

/// 好友申请：插入、按对/按 id 读取、收件箱/发件箱、条件接受/拒绝幂等。
#[tokio::test]
async fn postgres_friend_request_roundtrip_and_state_machine() {
    let Some(url) = pg_url() else { return };
    let repo = PgRelationsRepo::open(&url)
        .await
        .expect("open relations pg repo");

    let from = unique_tag("fr-from");
    let to = unique_tag("fr-to");
    let req_id = unique_tag("fr-id");
    let t = now();

    assert_eq!(
        repo.insert_friend_request(&req_id, &from, &to, "在吗", t)
            .await
            .expect("insert request"),
        1
    );

    let pair = repo
        .friend_request_by_pair(&from, &to)
        .await
        .expect("by pair")
        .expect("pair exists");
    assert_eq!(pair.0, req_id);
    assert_eq!(pair.1, "pending");

    let row = repo
        .friend_request_by_id(&req_id)
        .await
        .expect("by id")
        .expect("row exists");
    assert_eq!(row.from_uid, from);
    assert_eq!(row.to_uid, to);
    assert_eq!(row.status, "pending");

    let incoming = repo.incoming_friend_requests(&to).await.expect("incoming");
    assert!(incoming.iter().any(|r| r.id == req_id));
    let outgoing = repo
        .outgoing_friend_requests(&from)
        .await
        .expect("outgoing");
    assert!(outgoing.iter().any(|r| r.id == req_id));

    // 条件接受：仅 pending 命中 1 行。
    assert_eq!(
        repo.accept_friend_request(&req_id).await.expect("accept"),
        1
    );
    // 重复接受：pending 已被抢占，0 行。
    assert_eq!(
        repo.accept_friend_request(&req_id)
            .await
            .expect("accept again"),
        0
    );

    // 再开一条拒绝路径：decline 也是条件 UPDATE。
    let req2 = unique_tag("fr-decline");
    repo.insert_friend_request(&req2, &to, &from, "hi", t)
        .await
        .expect("insert decline request");
    assert_eq!(
        repo.decline_friend_request(&req2).await.expect("decline"),
        1
    );
    assert_eq!(
        repo.decline_friend_request(&req2)
            .await
            .expect("decline again"),
        0
    );

    // 清理。
    let _ = repo.accept_friend_request(&req2).await;
}

/// 好友关系：单向存在、双向互友、备注与双向删除。
#[tokio::test]
async fn postgres_friends_ensure_existence_mutual_and_remark() {
    let Some(url) = pg_url() else { return };
    let repo = PgRelationsRepo::open(&url)
        .await
        .expect("open relations pg repo");

    let x = unique_tag("fr-x");
    let y = unique_tag("fr-y");
    let t = now();

    assert_eq!(
        repo.ensure_friend(&x, &y, "request", t)
            .await
            .expect("ensure x→y"),
        1
    );
    assert!(repo.friend_exists(&x, &y).await.expect("x→y exists"));
    assert!(!repo.friend_exists(&y, &x).await.expect("y→x exists"));
    assert!(!repo.mutual_friends(&x, &y).await.expect("not mutual"));

    assert_eq!(
        repo.ensure_friend(&y, &x, "request", t)
            .await
            .expect("ensure y→x"),
        1
    );
    assert!(repo.mutual_friends(&x, &y).await.expect("mutual"));

    assert_eq!(
        repo.set_friend_remark("老铁", &x, &y)
            .await
            .expect("remark"),
        1
    );

    assert_eq!(repo.delete_friend(&x, &y).await.expect("delete x→y"), 1);
    assert!(!repo
        .mutual_friends(&x, &y)
        .await
        .expect("mutual after delete"));
    let _ = repo.delete_friend(&y, &x).await;
}

/// 陌生人请求箱：幂等 upsert、收件/发件、条件决定、单向直发许可、陌生人开关。
#[tokio::test]
async fn postgres_stranger_requests_and_settings() {
    let Some(url) = pg_url() else { return };
    let repo = PgRelationsRepo::open(&url)
        .await
        .expect("open relations pg repo");

    let f = unique_tag("str-f");
    let t = unique_tag("str-t");
    let req = unique_tag("str-id");
    let now_t = now();

    assert_eq!(
        repo.upsert_message_request(&req, &f, &t, "你好", now_t)
            .await
            .expect("upsert"),
        1
    );
    // 同 from→to→pending 幂等覆盖文本/时间，不新增行。
    assert_eq!(
        repo.upsert_message_request(&req, &f, &t, "再问", now_t + 1)
            .await
            .expect("upsert again"),
        1
    );

    let incoming = repo.incoming_message_requests(&t).await.expect("incoming");
    assert!(incoming.iter().any(|r| r.id == req));
    let outgoing = repo.outgoing_message_requests(&f).await.expect("outgoing");
    assert!(outgoing.iter().any(|r| r.id == req));

    // 尚未 accepted：无直发许可。
    assert!(!repo
        .accepted_message_request(&f, &t)
        .await
        .expect("accepted before decide"));

    assert_eq!(
        repo.decide_message_request("accepted", &req, &t)
            .await
            .expect("decide accepted"),
        1
    );
    // 重复决定：pending 已抢占，0 行。
    assert_eq!(
        repo.decide_message_request("declined", &req, &t)
            .await
            .expect("decide again"),
        0
    );
    assert!(repo
        .accepted_message_request(&f, &t)
        .await
        .expect("accepted after decide"));
    // 单向：反向不成立。
    assert!(!repo
        .accepted_message_request(&t, &f)
        .await
        .expect("accepted reverse"));

    // 陌生人开关：无行 None，UPSERT 写入并读回。
    let user = unique_tag("str-set");
    assert_eq!(
        repo.allow_strangers(&user).await.expect("allow absent"),
        None
    );
    assert_eq!(
        repo.set_allow_strangers(&user, false)
            .await
            .expect("set false"),
        1
    );
    assert_eq!(
        repo.allow_strangers(&user).await.expect("allow false"),
        Some(0)
    );
    assert_eq!(
        repo.set_allow_strangers(&user, true)
            .await
            .expect("set true"),
        1
    );
    assert_eq!(
        repo.allow_strangers(&user).await.expect("allow true"),
        Some(1)
    );

    let _ = repo.decide_message_request("declined", &req, &t).await;
}

/// 并发幂等：两条竞争接受同一申请，只有一方命中 pending 行（条件 UPDATE 兜底）。
#[tokio::test]
async fn postgres_concurrent_accept_only_one_wins() {
    let Some(url) = pg_url() else { return };
    let repo = PgRelationsRepo::open(&url)
        .await
        .expect("open relations pg repo");

    let from = unique_tag("cc-from");
    let to = unique_tag("cc-to");
    let req_id = unique_tag("cc-id");
    let t = now();

    repo.insert_friend_request(&req_id, &from, &to, "hi", t)
        .await
        .expect("insert");

    let repo_a = repo.clone();
    let repo_b = repo.clone();
    let id_a = req_id.clone();
    let id_b = req_id.clone();
    let (a, b) = tokio::join!(
        async move { repo_a.accept_friend_request(&id_a).await.expect("accept a") },
        async move { repo_b.accept_friend_request(&id_b).await.expect("accept b") },
    );
    assert_eq!(a + b, 1, "并发接受只能一方抢占 pending 行");

    let _ = repo.accept_friend_request(&req_id).await;
}
