//! #652 子域 B：PG 消息仓储并发与 MEDIUM 细节回归（真实 PostgreSQL 集成测试）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行；缺失时 early-return（不计 `#[ignore]`）。
//! 所有测试函数统一 `postgres_` 前缀，供 CI 的 `postgres_` 过滤器 / 自动发现选中。
//! 本文件自包含连接与清理辅助（每个集成测试二进制独立编译，不能共享他文件 helper）。
//!
//! 覆盖：
//! - `clear_local_history` 并发乱序不回退、并发首清只发一条事件；
//! - 首次并发 `ack` 同 seq 不撞主键、最终游标最大；
//! - `stored_ack` 的 owner_type 跨属主隔离与并发单调；
//! - `ConversationScope::Only(&[])` 在 PG 侧为空集；
//! - M030 两表读路径 JOIN 语义（SQL 播种，替代已删的未接线 session_* 写方法测试）。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_message::{OwnerType, PgMessageError, PgMessageStore};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pgmsgc-{}-{nanos}", std::process::id())
}

/// 每个测试用独立 tag 前缀，结束后只清理本测试写入的行，不碰其他测试/作业数据。
async fn cleanup(store: &PgMessageStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM mailbox WHERE owner_id LIKE $1",
        "DELETE FROM owner_seq WHERE owner_id LIKE $1",
        "DELETE FROM read_cursor WHERE owner_id LIKE $1",
        "DELETE FROM conversation_pref WHERE conv_id LIKE $1",
        "DELETE FROM conversation_projection WHERE conv_id LIKE $1",
        "DELETE FROM member_snapshot WHERE owner_id LIKE $1",
        "DELETE FROM mailbox_change WHERE owner_id LIKE $1",
        "DELETE FROM device_cursor WHERE conv_id LIKE $1",
        "DELETE FROM delivery_task WHERE msg_id LIKE $1",
        "DELETE FROM conversation_clear WHERE conv_id LIKE $1",
        "DELETE FROM conversation_event WHERE conv_id LIKE $1",
        "DELETE FROM session_unread_flag WHERE conv_id LIKE $1",
        "DELETE FROM session_local_delete WHERE conv_id LIKE $1",
    ] {
        sqlx::query(sql)
            .bind(like.as_str())
            .execute(pool)
            .await
            .expect("cleanup delete must succeed");
    }
}

async fn connect() -> Option<(PgMessageStore, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let store = PgMessageStore::open(&url)
        .await
        .expect("connect to real PostgreSQL");
    Some((store, tag))
}

/// 已存在水位 100 时，两个并发 clear（20 与 100）不得把水位回退到 20，
/// 也不得为陈旧/同值调用重复写 conversation.cleared 事件。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_clear_local_history_concurrent_never_rolls_back_or_duplicates_event() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG clear 并发回退测试");
        return;
    };
    let conv = format!("{tag}-clear-rollback");
    let user = format!("{tag}-bob");
    let owner = (OwnerType::Group, conv.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .unwrap();
    // 直接把投影头与水位都播种到 100（模拟此前已清空到 100）。
    sqlx::query("UPDATE conversation_projection SET last_seq = 100 WHERE conv_id = $1")
        .bind(&conv)
        .execute(store.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO conversation_clear(user_id, conv_id, cleared_before_seq, updated_at)
         VALUES ($1, $2, 100, 1)
         ON CONFLICT (user_id, conv_id) DO UPDATE SET cleared_before_seq = 100",
    )
    .bind(&user)
    .bind(&conv)
    .execute(store.pool())
    .await
    .unwrap();

    let store2 = store.clone();
    let (r_stale, r_same) = tokio::join!(
        store.clear_local_history(&user, &conv, 20),
        store2.clear_local_history(&user, &conv, 100),
    );
    assert_eq!(r_stale.expect("stale clear ok"), 100);
    assert_eq!(r_same.expect("same clear ok"), 100);

    let water: i64 = sqlx::query_scalar(
        "SELECT cleared_before_seq FROM conversation_clear WHERE user_id = $1 AND conv_id = $2",
    )
    .bind(&user)
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(water, 100, "并发乱序 clear 不得回退水位");

    let events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_event
          WHERE conv_id = $1 AND kind = 'conversation.cleared'",
    )
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(events, 0, "水位未前进时不得重复发 cleared 事件");

    cleanup(&store, &tag).await;
}

/// 全新会话上两个并发 clear（100 与 20，均 clamp 到 head=3）：最终水位为最大 3，
/// 且只有实际前进的那一个事务写一条 conversation.cleared 事件。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_clear_local_history_concurrent_fresh_conv_single_event() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG clear 并发首清测试");
        return;
    };
    let conv = format!("{tag}-clear-fresh");
    let user = format!("{tag}-bob");
    let owner = (OwnerType::Group, conv.as_str());
    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-m{i}"), "{}")
            .await
            .unwrap();
    }

    let store2 = store.clone();
    let (r_high, r_low) = tokio::join!(
        store.clear_local_history(&user, &conv, 100),
        store2.clear_local_history(&user, &conv, 20),
    );
    assert_eq!(r_high.expect("high clear ok"), 3);
    assert_eq!(r_low.expect("low clear ok"), 3);

    let water: i64 = sqlx::query_scalar(
        "SELECT cleared_before_seq FROM conversation_clear WHERE user_id = $1 AND conv_id = $2",
    )
    .bind(&user)
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(water, 3, "并发首清最终取 clamp 后的最大水位");

    let events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_event
          WHERE conv_id = $1 AND kind = 'conversation.cleared'",
    )
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(events, 1, "并发首清只允许一条 cleared 事件");

    cleanup(&store, &tag).await;
}

/// 首次并发 ack 同一 seq：不得撞 read_cursor 主键，恰好一个返回 true，最终游标=3。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_ack_concurrent_first_same_seq_no_pk_error() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 并发同 seq 首 ack 测试");
        return;
    };
    let oid = format!("{tag}-ack-same");
    let user = format!("{tag}-au");
    let owner = (OwnerType::Direct, oid.as_str());
    store
        .append(owner, "a", "text", &format!("{tag}-m1"), "{}")
        .await
        .unwrap();

    let mut tasks = Vec::with_capacity(5);
    for _ in 0..5 {
        let store = store.clone();
        let oid = oid.clone();
        let user = user.clone();
        tasks.push(tokio::spawn(async move {
            store.ack((OwnerType::Direct, &oid), &user, 3).await
        }));
    }
    let mut true_count = 0usize;
    for task in tasks {
        let advanced = task.await.expect("spawned ack task").expect("ack ok");
        if advanced {
            true_count += 1;
        }
    }
    assert_eq!(true_count, 1, "同 seq 并发首 ack 恰好一个前进");

    let cursor: i64 = sqlx::query_scalar(
        "SELECT last_ack_seq FROM read_cursor WHERE owner_type = 'direct' AND owner_id = $1 AND user_id = $2",
    )
    .bind(&oid)
    .bind(&user)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(cursor, 3);

    cleanup(&store, &tag).await;
}

/// 全新游标上 5 路并发 ack 不同 seq（1..=5）：不得撞主键/报错，最终游标取最大 5，
/// 且至少首次插入返回 true；乱序到达时陈旧 seq 被单调守卫拒绝也不回退。
#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
async fn postgres_ack_concurrent_mixed_seq_monotonic_max() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 混合 seq 并发 ack 测试");
        return;
    };
    let oid = format!("{tag}-ack-mixed");
    let user = format!("{tag}-au2");
    let owner = (OwnerType::Direct, oid.as_str());
    store
        .append(owner, "a", "text", &format!("{tag}-m1"), "{}")
        .await
        .unwrap();

    let mut tasks = Vec::with_capacity(5);
    for seq in 1..=5u64 {
        let store = store.clone();
        let oid = oid.clone();
        let user = user.clone();
        tasks.push(tokio::spawn(async move {
            store.ack((OwnerType::Direct, &oid), &user, seq).await
        }));
    }
    let mut true_count = 0usize;
    for task in tasks {
        let advanced = task.await.expect("spawned ack task").expect("ack ok");
        if advanced {
            true_count += 1;
        }
    }
    assert!(true_count >= 1, "首次插入必须有一个 ack 前进");

    let cursor: i64 = sqlx::query_scalar(
        "SELECT last_ack_seq FROM read_cursor WHERE owner_type = 'direct' AND owner_id = $1 AND user_id = $2",
    )
    .bind(&oid)
    .bind(&user)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(cursor, 5, "混合 seq 并发最终游标必须是最大值");

    cleanup(&store, &tag).await;
}

/// stored_ack 必须带 owner_type 过滤：相同 owner_id 字符串跨 direct/group 两个
/// owner_type 时，只退役本属主（投影解析为 direct）的投递任务，不误退 group 任务。
#[tokio::test]
async fn postgres_stored_ack_cross_owner_isolation() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG stored_ack 跨属主测试");
        return;
    };
    let conv = format!("{tag}-cross");
    let msg_direct = format!("{tag}-direct-m1");
    let msg_group = format!("{tag}-group-m1");

    // direct 属主写一条消息，投影 owner_type='direct'。
    store
        .append(
            (OwnerType::Direct, conv.as_str()),
            "alice",
            "text",
            &msg_direct,
            "{}",
        )
        .await
        .unwrap();
    // 同 owner_id 字符串、不同 owner_type='group' 的信箱行（模拟跨类型 id 碰撞）。
    sqlx::query(
        "INSERT INTO mailbox(owner_type, owner_id, seq, msg_id, sender, type_id, payload,
                             sent_at_ms, withdrawn, sender_device, body_kind, edit_version,
                             recalled_at_ms, forward_of)
         VALUES ('group', $1, 1, $2, 'alice', 'text', '{}', 1, 0, 'dev', 'plain', 0, NULL, NULL)",
    )
    .bind(&conv)
    .bind(&msg_group)
    .execute(store.pool())
    .await
    .unwrap();
    // 两条投递任务分别属于 direct / group 消息，同一用户同一设备。
    for msg in [&msg_direct, &msg_group] {
        sqlx::query(
            "INSERT INTO delivery_task(msg_id, target_user, target_device, state, created_at, updated_at)
             VALUES ($1, 'bob', 'dev1', 'pending', 1, 1)
             ON CONFLICT (msg_id, target_user, target_device) DO NOTHING",
        )
        .bind(msg)
        .execute(store.pool())
        .await
        .unwrap();
    }

    assert!(store
        .stored_ack("bob", "dev1", &conv, 1)
        .await
        .expect("stored ack"));

    let state_direct: String = sqlx::query_scalar(
        "SELECT state FROM delivery_task WHERE msg_id = $1 AND target_user = 'bob' AND target_device = 'dev1'",
    )
    .bind(&msg_direct)
    .fetch_one(store.pool())
    .await
    .unwrap();
    let state_group: String = sqlx::query_scalar(
        "SELECT state FROM delivery_task WHERE msg_id = $1 AND target_user = 'bob' AND target_device = 'dev1'",
    )
    .bind(&msg_group)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(state_direct, "stored", "本属主任务应退役");
    assert_eq!(state_group, "pending", "跨 owner_type 任务不得被误更新");

    cleanup(&store, &tag).await;
}

/// 同一设备并发 stored_ack（seq 1 与 2）不报错，最终存储游标取最大 2。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_stored_ack_concurrent_monotonic() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG stored_ack 并发测试");
        return;
    };
    let conv = format!("{tag}-sack-conc");
    let owner = (OwnerType::Group, conv.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .unwrap();

    let s1 = store.clone();
    let s2 = store.clone();
    let (r1, r2) = tokio::join!(
        s1.stored_ack("bob", "devc", &conv, 1),
        s2.stored_ack("bob", "devc", &conv, 2),
    );
    assert!(r1.is_ok(), "seq1 stored_ack 不得报错: {r1:?}");
    assert!(r2.is_ok(), "seq2 stored_ack 不得报错: {r2:?}");

    let cursor: i64 = sqlx::query_scalar(
        "SELECT stored_cursor FROM device_cursor WHERE device_id = 'devc' AND conv_id = $1",
    )
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(cursor, 2, "并发 stored_ack 最终游标必须是最大值");

    cleanup(&store, &tag).await;
}

/// 未知会话（投影与 mailbox 均无属主）的 PG stored_ack 必须显式 BadOwner：
/// 不得静默推进 device_cursor 后返回 Ok(true)；错误在 begin/推进前发生，无游标行。
#[tokio::test]
async fn postgres_stored_ack_unknown_conv_returns_bad_owner_without_cursor() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 未知会话 stored_ack 测试");
        return;
    };
    let unknown = format!("{tag}-ack-unknown");

    let err = store
        .stored_ack("bob", "devu", &unknown, 3)
        .await
        .expect_err("未知会话必须 BadOwner");
    assert!(
        matches!(&err, PgMessageError::BadOwner(c) if c.as_str() == unknown),
        "期望 PgMessageError::BadOwner({unknown})，实际 {err:?}"
    );

    let rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM device_cursor WHERE device_id = 'devu' AND conv_id = $1",
    )
    .bind(&unknown)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(rows, 0, "未知会话不得创建 device_cursor 行");

    cleanup(&store, &tag).await;
}

/// `ConversationScope::Only(&[])` 在 PG 侧必须是空集（AND FALSE），不能退化为全量。
#[tokio::test]
async fn postgres_conversations_empty_only_scope_returns_empty() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 空 scope 测试");
        return;
    };
    let conv = format!("{tag}-scope");
    let owner = (OwnerType::Group, conv.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .unwrap();

    let all = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    assert!(
        all.items.iter().any(|r| r.conv_id == conv),
        "前置：All 能看到会话"
    );

    let empty = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::Only(&[]),
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    assert!(
        empty.items.is_empty(),
        "Only(&[]) 必须返回空集，实际 {} 条",
        empty.items.len()
    );

    cleanup(&store, &tag).await;
}

/// M030 两表的 PG 读路径 JOIN 语义（替代已删的死写方法测试）：直接用 SQL 播种
/// session_unread_flag / session_local_delete，验证默认列表隐藏窗口内墓碑、
/// 回收站可见、恢复后可见、过期墓碑放行，以及手动未读基线叠加。
#[tokio::test]
async fn postgres_conversations_device_local_join_reads_seeded_tombstones() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG M030 JOIN 读测试");
        return;
    };
    let now = i64::try_from(wxlike_core::types::now_ms()).unwrap_or(i64::MAX);
    let conv = format!("{tag}-join");
    let owner = (OwnerType::Direct, conv.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .unwrap();

    // 手动未读基线 manual_unread_seq=0 → head=1，manual_unread=1。
    sqlx::query(
        "INSERT INTO session_unread_flag(user_id, conv_id, manual_unread_seq, marked_at_ms)
         VALUES ('bob', $1, 0, $2)",
    )
    .bind(&conv)
    .bind(now)
    .execute(store.pool())
    .await
    .unwrap();

    let page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let row = page.items.iter().find(|r| r.conv_id == conv).expect("row");
    assert_eq!(row.manual_unread, 1);

    // 窗口内 deleted 墓碑：默认列表隐藏。
    sqlx::query(
        "INSERT INTO session_local_delete(user_id, conv_id, status, deleted_at_ms, recover_until_ms, restored_at_ms)
         VALUES ('bob', $1, 'deleted', 1, $2, NULL)",
    )
    .bind(&conv)
    .bind(now + 7 * 24 * 3600 * 1000)
    .execute(store.pool())
    .await
    .unwrap();
    let hidden = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    assert!(
        hidden.items.iter().all(|r| r.conv_id != conv),
        "窗口内删除应隐藏"
    );

    // 回收站（include_deleted=true）可见，带状态与恢复时间。
    let bin = store
        .conversations_managed(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
            true,
        )
        .await
        .unwrap();
    let bin_row = bin
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("bin row");
    assert_eq!(bin_row.local_delete_status.as_deref(), Some("deleted"));
    assert!(bin_row.recover_until_ms.is_some());

    // 恢复后默认列表重新可见，状态 restored。
    sqlx::query(
        "UPDATE session_local_delete SET status = 'restored', restored_at_ms = $2
          WHERE user_id = 'bob' AND conv_id = $1",
    )
    .bind(&conv)
    .bind(now)
    .execute(store.pool())
    .await
    .unwrap();
    let restored = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let restored_row = restored
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("restored row");
    assert_eq!(
        restored_row.local_delete_status.as_deref(),
        Some("restored")
    );

    // 过期墓碑（recover_until_ms=1）在默认列表放行。
    let conv_exp = format!("{tag}-join-exp");
    store
        .append(
            (OwnerType::Direct, conv_exp.as_str()),
            "alice",
            "text",
            &format!("{tag}-e1"),
            "{}",
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO session_local_delete(user_id, conv_id, status, deleted_at_ms, recover_until_ms, restored_at_ms)
         VALUES ('bob', $1, 'deleted', 1, 1, NULL)",
    )
    .bind(&conv_exp)
    .execute(store.pool())
    .await
    .unwrap();
    let expired = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let exp_row = expired
        .items
        .iter()
        .find(|r| r.conv_id == conv_exp)
        .expect("expired row visible");
    assert_eq!(exp_row.local_delete_status.as_deref(), Some("deleted"));
    assert_eq!(exp_row.recover_until_ms, Some(1));

    cleanup(&store, &tag).await;
}
