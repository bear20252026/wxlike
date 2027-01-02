//! 原生 PostgreSQL 消息仓储追加集成测试（#571 方向 2：conversations 设备本地语义 M030 + 仓储余项）。
//!
//! 仅 `WXLIKE_TEST_PG_URL` 存在时执行；全部 `postgres_` 前缀，由 pg_platform_tests.sh 的
//! message 段选中。从 `postgres_message_store.rs` 拆出以保持单测试文件低于 1200 行红线。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_message::{
    MailError, MessageStorePort, MessageStorePortError, OwnerType, PgMessageError, PgMessageStore,
    SyncDirective,
};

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
    format!("pgmsgx-{}-{nanos}", std::process::id())
}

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

// ===========================================================================
// #652 说明：早期本文件曾含 3 个直接调用 PgMessageStore 未接线 session_* 写方法
// （session_mark_unread / session_local_delete / session_restore_local 等）的 PG
// 测试。这些方法已按 #657 反死代码红线从 pg_store_write.rs 删除（不在
// MessageStorePort trait、无生产调用、本单不新增 HTTP API），对应只测死代码的
// 测试一并删除。M030 两表的 PG 读路径 JOIN 语义改由 postgres_msg_concurrency.rs 的
// postgres_conversations_device_local_join_reads_seeded_tombstones 用 SQL 播种覆盖；
// 设备本地会话写语义的活实现与等价测试在 SQLite 侧 session_manage.rs / g03_06。
// ===========================================================================

// ===========================================================================
// #571 方向 2「PG 消息仓储余项」env-gated 集成测试：changes 事件流、
// withdraw_as 代撤、withdraw_within 时间窗、member_log 入账、conversation_clear
// 清空水位。全部 `postgres_` 前缀，由 pg_platform_tests.sh 的 message 段选中；
// 未设置 WXLIKE_TEST_PG_URL 时开头 early-return（不计 ignored）。本块只追加在
// 文件尾部，不改动既有用例 / import / cleanup；额外清理 member_log /
// conversation_clear / conversation_event 三张表。
// ===========================================================================

/// 余项测试专用清理：在既有 `cleanup` 之外补删 member_log / conversation_clear /
/// conversation_event（均以 tag 前缀归属本测试，不碰其他作业数据）。
async fn cleanup_rest_msg_rest(store: &PgMessageStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM member_log WHERE owner_id LIKE $1",
        "DELETE FROM conversation_clear WHERE conv_id LIKE $1",
        "DELETE FROM conversation_event WHERE conv_id LIKE $1",
    ] {
        sqlx::query(sql)
            .bind(like.as_str())
            .execute(pool)
            .await
            .expect("cleanup rest delete must succeed");
    }
}

/// changes：升序、满页游标、增量 since、limit=0 截断到 1，字段对齐 MailChange。
#[tokio::test]
async fn postgres_rest_changes_order_pagination_and_clamp() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG changes 测试");
        return;
    };
    let oid = format!("{tag}-changes");
    let owner = (OwnerType::Group, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-c{i}"), "{}")
            .await
            .unwrap();
    }
    // 三条作者撤回 → mailbox_change version 1/2/3（#change 独立序列）。
    for i in 1..=3u64 {
        port.withdraw(owner, &format!("{tag}-c{i}"), "alice")
            .await
            .expect("author withdraw");
    }

    let (all, next) = port.changes(owner, 0, 10).await.expect("changes all");
    assert_eq!(all.len(), 3);
    assert_eq!(next, None, "未满页无下一页游标");
    assert_eq!(
        all.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert!(all.iter().all(|c| c.kind == "recall" && c.actor == "alice"));
    assert_eq!(all[0].msg_id, format!("{tag}-c1"));
    assert!(all[0].at_ms > 0, "at_ms 落库为真实时间戳");

    // 满页：limit=2 返回末条 version=2 作游标；续拉 version>2 得第 3 条。
    let (page1, cursor) = port.changes(owner, 0, 2).await.expect("changes page1");
    assert_eq!(
        page1.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(cursor, Some(2));
    let (page2, cursor2) = port
        .changes(owner, cursor.unwrap(), 2)
        .await
        .expect("changes page2");
    assert_eq!(page2.iter().map(|c| c.version).collect::<Vec<_>>(), vec![3]);
    assert_eq!(cursor2, None);

    // 增量 since_version：严格大于游标。
    let (delta, _) = port.changes(owner, 1, 10).await.expect("changes delta");
    assert_eq!(
        delta.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![2, 3]
    );

    // 截断：limit=0 被 clamp 到 1（至少返回 1 条），满页游标为该条 version。
    let (clamped, clamped_next) = port.changes(owner, 0, 0).await.expect("changes clamp");
    assert_eq!(clamped.len(), 1);
    assert_eq!(clamped[0].version, 1);
    assert_eq!(clamped_next, Some(1));

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// withdraw_as：非作者 mod 代撤成功（不校验 sender），事件 actor 记 mod；
/// 重复代撤 / 不存在消息拒绝且不产生第二条事件。
#[tokio::test]
async fn postgres_rest_withdraw_as_without_author_check_records_actor() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG withdraw_as 测试");
        return;
    };
    let oid = format!("{tag}-was");
    let owner = (OwnerType::Group, oid.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-w1"), "{}")
        .await
        .unwrap();
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    port.withdraw_as(owner, &format!("{tag}-w1"), "mod")
        .await
        .expect("moderator withdraw_as");

    let (mails, _) = store.fetch(owner, 0, 10).await.unwrap();
    let m1 = mails
        .iter()
        .find(|m| m.msg_id == format!("{tag}-w1"))
        .expect("m1 remains (logical delete)");
    assert!(m1.withdrawn);
    assert!(m1.recalled_at_ms.is_some());

    let (kind, actor, version): (String, String, i64) = sqlx::query_as(
        "SELECT kind, actor, version FROM mailbox_change
          WHERE owner_type = 'group' AND owner_id = $1 ORDER BY version",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .expect("mailbox_change row");
    assert_eq!(
        (kind.as_str(), actor.as_str(), version),
        ("recall", "mod", 1)
    );

    let repeat = port
        .withdraw_as(owner, &format!("{tag}-w1"), "mod")
        .await
        .expect_err("重复代撤必须拒绝");
    assert!(matches!(
        repeat,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));
    let ghost = port
        .withdraw_as(owner, &format!("{tag}-ghost"), "mod")
        .await
        .expect_err("不存在消息代撤必须拒绝");
    assert!(matches!(
        ghost,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));
    let change_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mailbox_change WHERE owner_id = $1")
            .bind(oid.as_str())
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(change_count, 1, "拒绝路径不写第二条变更事件");

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// withdraw_within：窗口内成功；超窗返回 RecallWindowElapsed(age) 且不落库；
/// 非作者优先 WithdrawRefused（作者校验先于窗口判定）。
#[tokio::test]
async fn postgres_rest_withdraw_within_window_success_and_elapsed() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG withdraw_within 测试");
        return;
    };
    let oid = format!("{tag}-wwin");
    let owner = (OwnerType::Group, oid.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-ok"), "{}")
        .await
        .unwrap();
    store
        .append(owner, "alice", "text", &format!("{tag}-old"), "{}")
        .await
        .unwrap();
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    // 窗口内（60s）作者撤回成功。
    port.withdraw_within(owner, &format!("{tag}-ok"), "alice", Some(60_000))
        .await
        .expect("within window withdraw succeeds");

    // 超窗：sleep 后用 1ms 窗口，返回 RecallWindowElapsed(age)，消息不被撤回。
    std::thread::sleep(std::time::Duration::from_millis(10));
    let err = port
        .withdraw_within(owner, &format!("{tag}-old"), "alice", Some(1))
        .await
        .expect_err("超窗必须拒绝");
    match err {
        MessageStorePortError::Postgres(PgMessageError::Channel(
            MailError::RecallWindowElapsed(age),
        )) => assert!(age >= 1, "age={age} 应至少为 1ms"),
        other => panic!("期望 RecallWindowElapsed，实际 {other:?}"),
    }
    let (mails, _) = store.fetch(owner, 0, 10).await.unwrap();
    let old = mails
        .iter()
        .find(|m| m.msg_id == format!("{tag}-old"))
        .expect("old message remains");
    assert!(!old.withdrawn, "超窗撤回不得落库");

    // 非作者：作者校验先于窗口，返回 WithdrawRefused。
    let forged = port
        .withdraw_within(owner, &format!("{tag}-old"), "mallory", Some(60_000))
        .await
        .expect_err("非作者必须拒绝");
    assert!(matches!(
        forged,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// member_log：入账 version 复用 #change 序列连续；head 版本；since 增量与 limit 截断；
/// 同时写一条 actor=system 的 mailbox_change（与 SQLite bump_change 共用版本空间）。
#[tokio::test]
async fn postgres_rest_member_log_append_version_head_and_since() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG member_log 测试");
        return;
    };
    let oid = format!("{tag}-member");
    let owner = (OwnerType::Group, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    assert_eq!(
        port.member_head_version(owner).await.expect("head empty"),
        0
    );

    let v1 = port
        .append_member_change(owner, "join", "u1", r#"{"role":"member"}"#)
        .await
        .expect("append join");
    assert_eq!(v1, 1);
    let v2 = port
        .append_member_change(owner, "leave", "u1", "{}")
        .await
        .expect("append leave");
    assert_eq!(v2, 2, "member_log 复用 #change 序列，version 连续");

    assert_eq!(port.member_head_version(owner).await.expect("head"), 2);

    let (kind, user_id, payload, version): (String, String, String, i64) = sqlx::query_as(
        "SELECT kind, user_id, payload, version FROM member_log
          WHERE owner_type = 'group' AND owner_id = $1 ORDER BY version LIMIT 1",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .expect("member_log row");
    assert_eq!(
        (kind.as_str(), user_id.as_str(), payload.as_str(), version),
        ("join", "u1", r#"{"role":"member"}"#, 1)
    );

    let delta = port
        .member_changes_since(owner, 1, 10)
        .await
        .expect("member delta");
    assert_eq!(delta.len(), 1);
    assert_eq!(delta[0].version, 2);
    assert_eq!(delta[0].kind, "leave");
    assert_eq!(delta[0].user_id, "u1");

    // limit=1 截断：只回 version=1。
    let first = port
        .member_changes_since(owner, 0, 1)
        .await
        .expect("member limit1");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].version, 1);

    let system_changes: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mailbox_change WHERE owner_id = $1 AND actor = 'system'",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(system_changes, 2, "两次成员入账各写一条 system 变更事件");

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// conversation_clear：写入水位、单调不回退、超头 clamp、影响会话列表 unread；
/// 其他用户视图隔离；仅在水位前进时写 conversation.cleared 事件；投影缺失 BadOwner。
#[tokio::test]
async fn postgres_rest_conversation_clear_monotonic_unread_and_event() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG conversation_clear 测试");
        return;
    };
    let conv = format!("{tag}-clear");
    let owner = (OwnerType::Group, conv.as_str());
    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-m{i}"), "{}")
            .await
            .unwrap();
    }
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());
    let bob = format!("{tag}-bob");
    let carol = format!("{tag}-carol");

    // bob 清空到 seq=2：返回 2；列表 unread = last_seq3 - max(ack0, clear2) = 1。
    let cleared = port
        .clear_local_history(&bob, &conv, 2)
        .await
        .expect("clear to 2");
    assert_eq!(cleared, 2);

    let page = store
        .conversations(
            &bob,
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::all(),
            None,
            10,
        )
        .await
        .expect("bob conversations");
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conv row");
    assert_eq!(row.cleared_before_seq, 2);
    assert_eq!(row.unread, 1);

    // 单调：更旧的水位 1 不能回退，仍返回 2，DB 行保持 2。
    let rolled = port
        .clear_local_history(&bob, &conv, 1)
        .await
        .expect("older watermark no rollback");
    assert_eq!(rolled, 2);
    let db_water: i64 = sqlx::query_scalar(
        "SELECT cleared_before_seq FROM conversation_clear WHERE user_id = $1 AND conv_id = $2",
    )
    .bind(&bob)
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(db_water, 2);

    // 超过头序的水位被 clamp 到 head=3，unread 归零。
    let to_head = port
        .clear_local_history(&bob, &conv, 99)
        .await
        .expect("clear beyond head clamped");
    assert_eq!(to_head, 3);
    let page2 = store
        .conversations(
            &bob,
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::all(),
            None,
            10,
        )
        .await
        .expect("bob conversations after head");
    let row2 = page2
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conv row 2");
    assert_eq!(row2.cleared_before_seq, 3);
    assert_eq!(row2.unread, 0);

    // 其他用户 carol 视图不受影响：无清空水位，unread=3。
    let page_c = store
        .conversations(
            &carol,
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::all(),
            None,
            10,
        )
        .await
        .expect("carol conversations");
    let row_c = page_c
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("carol conv row");
    assert_eq!(row_c.cleared_before_seq, 0);
    assert_eq!(row_c.unread, 3);

    // 域事件仅在水位实际前进时写：0→2、2→3 共 2 条；2→2（传 1 被 max 挡住）不写。
    let event_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_event
          WHERE conv_id = $1 AND kind = 'conversation.cleared'",
    )
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(event_count, 2);

    // 投影缺失（未删除）拒绝 BadOwner。
    let missing = port
        .clear_local_history(&bob, &format!("{tag}-nope"), 1)
        .await
        .expect_err("missing projection must be rejected");
    assert!(
        matches!(
            missing,
            MessageStorePortError::Postgres(PgMessageError::BadOwner(_))
        ),
        "期望 BadOwner，实际 {missing:?}"
    );

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// PG 端口新补齐的四条路径：sender_of / reset_member_snapshot / sync_plan /
/// conversation_prefs，与 SQLite 参考语义一致。
#[tokio::test]
async fn postgres_rest_sender_snapshot_sync_plan_and_prefs() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 成员/撤回辅助测试");
        return;
    };
    let oid = format!("{tag}-aux");
    let owner = (OwnerType::Group, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());
    let msg_id = format!("{tag}-m1");
    store
        .append(owner, "alice", "text", &msg_id, "{}")
        .await
        .unwrap();

    assert_eq!(
        port.sender_of(owner, &msg_id).await.unwrap(),
        Some("alice".to_string())
    );
    assert_eq!(port.sender_of(owner, "missing").await.unwrap(), None);

    port.reset_member_snapshot(
        owner,
        &["carol".to_string(), "bob".to_string(), "carol".to_string()],
    )
    .await
    .unwrap();
    let mut members = port.members(owner).await.unwrap();
    members.sort();
    assert_eq!(members, vec!["bob".to_string(), "carol".to_string()]);
    port.reset_member_snapshot(owner, &["alice".to_string()])
        .await
        .unwrap();
    assert_eq!(
        port.members(owner).await.unwrap(),
        vec!["alice".to_string()]
    );

    assert_eq!(
        port.sync_plan(owner, 0).await.unwrap(),
        SyncDirective::UpToDate
    );
    port.append_member_change(owner, "join", "bob", "{}")
        .await
        .unwrap();
    port.append_member_change(owner, "role_change", "bob", "{}")
        .await
        .unwrap();
    assert_eq!(
        port.sync_plan(owner, 1).await.unwrap(),
        SyncDirective::Delta { since_version: 1 }
    );
    assert_eq!(
        port.sync_plan(owner, 2).await.unwrap(),
        SyncDirective::UpToDate
    );
    assert_eq!(
        port.sync_plan(owner, 5).await.unwrap(),
        SyncDirective::FullResync
    );
    assert!(!port.conversation_prefs("bob", &oid).await.unwrap().archived);

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}
