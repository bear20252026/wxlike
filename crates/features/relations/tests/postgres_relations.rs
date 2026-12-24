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

/// 群读模型 + 闸门 + 共同群：表头/存在性/角色/成员名单/计数、共同活跃群交集排除
/// 已解散与单边群，消息闸门由陌生人到互友的分类顺序。
#[tokio::test]
async fn postgres_group_reads_gate_and_shared_ids() {
    let Some(url) = pg_url() else { return };
    let repo = PgRelationsRepo::open(&url)
        .await
        .expect("open relations pg repo");
    let pool = repo.pool().clone();

    let a = unique_tag("gr-a");
    let b = unique_tag("gr-b");
    let active = unique_tag("gr-active");
    let shared = unique_tag("gr-shared");
    let dissolved = unique_tag("gr-dissolved");
    let a_only = unique_tag("gr-aonly");
    let t = now();

    let seed_group = |g: &str, owner: &str, created: i64| {
        sqlx::query("INSERT INTO groups(id, name, owner_uid, created_at) VALUES($1, $2, $3, $4)")
            .bind(g)
            .bind("群")
            .bind(owner)
            .bind(created)
            .execute(&pool)
    };
    let seed_member = |g: &str, user: &str, role: &str, joined: i64| {
        sqlx::query(
            "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
             VALUES($1, $2, $3, '', $4)",
        )
        .bind(g)
        .bind(user)
        .bind(role)
        .bind(joined)
        .execute(&pool)
    };

    seed_group(&active, &a, t).await.expect("seed active group");
    sqlx::query(
        "INSERT INTO group_meta(group_id, visibility, dissolved_at) VALUES($1, 'public', NULL)",
    )
    .bind(&active)
    .execute(&pool)
    .await
    .expect("seed active meta");
    seed_member(&active, &a, "owner", t)
        .await
        .expect("active a");
    seed_member(&active, &b, "member", t + 1)
        .await
        .expect("active b");

    seed_group(&shared, &a, t + 100)
        .await
        .expect("seed shared group");
    seed_member(&shared, &a, "owner", t + 100)
        .await
        .expect("shared a");
    seed_member(&shared, &b, "member", t + 101)
        .await
        .expect("shared b");

    seed_group(&dissolved, &a, t + 200)
        .await
        .expect("seed dissolved group");
    seed_member(&dissolved, &a, "owner", t + 200)
        .await
        .expect("dissolved a");
    seed_member(&dissolved, &b, "member", t + 201)
        .await
        .expect("dissolved b");
    sqlx::query(
        "INSERT INTO group_meta(group_id, visibility, dissolved_at) VALUES($1, 'public', $2) \
         ON CONFLICT(group_id) DO UPDATE SET dissolved_at = excluded.dissolved_at",
    )
    .bind(&dissolved)
    .bind(t + 202)
    .execute(&pool)
    .await
    .expect("seed dissolved meta");

    seed_group(&a_only, &a, t + 300)
        .await
        .expect("seed a-only group");
    seed_member(&a_only, &a, "owner", t + 300)
        .await
        .expect("a-only a");

    // 表头 / 存在性 / 群主。
    let header = repo
        .group_header(&active)
        .await
        .expect("header")
        .expect("header row");
    assert_eq!(header.id, active);
    assert_eq!(header.owner_uid, a);
    assert!(repo.group_exists(&active).await.expect("exists"));
    assert!(repo
        .group_header(&a_only)
        .await
        .expect("a-only header")
        .is_some());
    assert_eq!(
        repo.group_owner(&active).await.expect("owner").as_deref(),
        Some(a.as_str())
    );

    // 角色 / 成员判定 / 名单 / 计数。
    assert_eq!(
        repo.group_member_role(&active, &b)
            .await
            .expect("role")
            .as_deref(),
        Some("member")
    );
    assert!(repo
        .group_has_member(&active, &b)
        .await
        .expect("has member"));
    assert!(!repo
        .group_has_member(&active, &unique_tag("gr-nobody"))
        .await
        .expect("outsider"));
    assert_eq!(
        repo.group_member_count(&active)
            .await
            .expect("member count"),
        2
    );
    assert_eq!(
        repo.group_admin_count(&active).await.expect("admin count"),
        0
    );
    let ids = repo.group_member_ids(&active).await.expect("member ids");
    assert!(ids.contains(&a));
    assert!(ids.contains(&b));
    assert_eq!(
        repo.group_ids_of_user(&b).await.expect("groups of b").len(),
        2
    );

    // 共同活跃群：交集 + 排除已解散与单边群，created_at ASC。
    let shared_ids = repo.shared_group_ids(&a, &b).await.expect("shared ids");
    assert_eq!(shared_ids, vec![active.clone(), shared.clone()]);
    assert!(!shared_ids.contains(&dissolved));
    assert!(!shared_ids.contains(&a_only));
    assert!(repo
        .shared_group_ids(&a, &unique_tag("gr-nobody"))
        .await
        .expect("shared none")
        .is_empty());

    // 闸门：非好友 → StrangerRequest；互为好友 → Allowed。
    assert!(matches!(
        repo.message_gate(&a, &b).await.expect("gate stranger"),
        wxlike_relations::port::MessageGate::StrangerRequest
    ));
    repo.ensure_friend(&a, &b, "request", t)
        .await
        .expect("friend a→b");
    repo.ensure_friend(&b, &a, "request", t)
        .await
        .expect("friend b→a");
    assert!(matches!(
        repo.message_gate(&a, &b).await.expect("gate friend"),
        wxlike_relations::port::MessageGate::Allowed
    ));

    // 清理兜底：按唯一前缀删除本次行。
    for sql in [
        "DELETE FROM group_members WHERE group_id LIKE $1",
        "DELETE FROM group_meta WHERE group_id LIKE $1",
        "DELETE FROM groups WHERE id LIKE $1",
        "DELETE FROM friends WHERE user_id LIKE $1 OR friend_id LIKE $1",
        "DELETE FROM blocks WHERE user_id LIKE $1 OR blocked_id LIKE $1",
    ] {
        let _ = sqlx::query(sql).bind("gr-%").execute(&pool).await;
    }
}
