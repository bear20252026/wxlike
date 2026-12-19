//! 原生 PostgreSQL 消息仓储追加集成测试（#571 方向 2：conversations 设备本地语义 M030 + 仓储余项）。
//!
//! 仅 `WXLIKE_TEST_PG_URL` 存在时执行；全部 `postgres_` 前缀，由 pg_platform_tests.sh 的
//! message 段选中。从 `postgres_message_store.rs` 拆出以保持单测试文件低于 1200 行红线。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_message::{
    MailError, MessageStorePort, MessageStorePortError, OwnerType, PgMessageError, PgMessageStore,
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
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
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
// #571 方向 2：conversations PG 设备本地语义（M030：session_unread_flag /
// session_local_delete）。本段追加在文件末尾，独立成组，避免与并行代理追加的
// 其他 PG 测试在文件中部冲突；合并时由编排统一处理。全部用例仅在
// WXLIKE_TEST_PG_URL 存在时运行（connect() 缺失即 early-return）。
// ===========================================================================

/// 清理本批两张设备本地表与会话域事件（共享 `cleanup` 未覆盖这三表）。
async fn cleanup_conv_local(store: &PgMessageStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM session_unread_flag WHERE conv_id LIKE $1",
        "DELETE FROM session_local_delete WHERE conv_id LIKE $1",
        "DELETE FROM conversation_event WHERE conv_id LIKE $1",
    ] {
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
    }
}

/// 手动未读基线叠加：先把账号已读游标推到 head（派生未读为 0），标记未读后
/// `manual_unread` 与叠加后的 `unread` 都为 1；清除标记后回到 0。
#[tokio::test]
async fn postgres_conversations_manual_unread_baseline_overlay_and_clear() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 手动未读测试");
        return;
    };
    let conv = format!("{tag}-manual");
    let owner = (OwnerType::Direct, conv.as_str());

    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-m{i}"), "{}")
            .await
            .unwrap()
            .expect("new seq");
    }
    // 账号已读游标推进到 head=3，派生未读归零，便于观察手动基线叠加。
    assert!(store.ack(owner, "bob", 3).await.unwrap());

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
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row");
    assert_eq!(row.manual_unread, 0);
    assert_eq!(row.unread, 0);

    // 标记未读：基线 = head-1 = 2，manual_unread = 3-2 = 1，叠加 unread = 1。
    let forced = store.session_mark_unread("bob", &conv).await.unwrap();
    assert_eq!(forced, 1);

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
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row after mark");
    assert_eq!(row.manual_unread, 1);
    assert_eq!(row.unread, 1, "手动基线差值应叠加进总未读");

    let baseline: i64 = sqlx::query_scalar(
        "SELECT manual_unread_seq FROM session_unread_flag WHERE user_id = $1 AND conv_id = $2",
    )
    .bind("bob")
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(baseline, 2);

    // 清除手动标记后回到 0。
    store.session_clear_unread_flag("bob", &conv).await.unwrap();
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
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row after clear");
    assert_eq!(row.manual_unread, 0);
    assert_eq!(row.unread, 0);

    cleanup_conv_local(&store, &tag).await;
    cleanup(&store, &tag).await;
}

/// 本机删除：窗口内默认列表隐藏、回收站（managed）可见并带状态/恢复时间；
/// 恢复后默认列表可见且状态为 restored；过期墓碑在默认列表放行；过期清理生效。
#[tokio::test]
async fn postgres_conversations_local_delete_filter_recover_and_restore() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 本机删除测试");
        return;
    };
    let conv = format!("{tag}-del");
    let owner = (OwnerType::Direct, conv.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-d1"), "{}")
        .await
        .unwrap()
        .expect("new seq");

    let state = store.session_local_delete("bob", &conv).await.unwrap();
    assert_eq!(state.status, "deleted");
    assert!(state.recover_until_ms > state.deleted_at_ms);

    // 窗口内重复删除幂等：返回同一墓碑，不延长恢复窗口。
    let again = store.session_local_delete("bob", &conv).await.unwrap();
    assert_eq!(again.recover_until_ms, state.recover_until_ms);

    // 默认列表隐藏窗口内墓碑。
    let default_page = store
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
        default_page.items.iter().all(|r| r.conv_id != conv),
        "窗口内本机删除会话不得出现在默认列表"
    );

    // 回收站（include_deleted=true）可见，带 status / recover_until_ms。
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
        .expect("recycle bin row");
    assert_eq!(bin_row.local_delete_status.as_deref(), Some("deleted"));
    assert!(bin_row.recover_until_ms.is_some());

    // 单读与回收站列表。
    let got = store
        .session_local_delete_get("bob", &conv)
        .await
        .unwrap()
        .expect("tombstone");
    assert_eq!(got.status, "deleted");
    let listed = store
        .session_list_deleted("bob", wxlike_core::types::now_ms())
        .await
        .unwrap();
    assert!(listed.iter().any(|s| s.conv_id == conv));

    // 恢复后默认列表重新可见，状态 restored；再次恢复是幂等 no-op。
    assert!(store.session_restore_local("bob", &conv).await.unwrap());
    let restored_page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let restored_row = restored_page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("restored row visible in default list");
    assert_eq!(
        restored_row.local_delete_status.as_deref(),
        Some("restored")
    );
    assert!(!store.session_restore_local("bob", &conv).await.unwrap());

    // 过期墓碑（recover_until_ms=1，早于当前时间）在默认列表放行。
    let conv_exp = format!("{tag}-exp");
    let owner_exp = (OwnerType::Direct, conv_exp.as_str());
    store
        .append(owner_exp, "alice", "text", &format!("{tag}-e1"), "{}")
        .await
        .unwrap()
        .expect("new seq");
    sqlx::query(
        "INSERT INTO session_local_delete(user_id, conv_id, status, deleted_at_ms, \
         recover_until_ms, restored_at_ms)
         VALUES ('bob', $1, 'deleted', 1, 1, NULL)
         ON CONFLICT (user_id, conv_id) DO NOTHING",
    )
    .bind(&conv_exp)
    .execute(store.pool())
    .await
    .unwrap();

    let expired_page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let expired_row = expired_page
        .items
        .iter()
        .find(|r| r.conv_id == conv_exp)
        .expect("expired tombstone row visible");
    assert_eq!(expired_row.local_delete_status.as_deref(), Some("deleted"));
    assert_eq!(expired_row.recover_until_ms, Some(1));

    // 物理清理过期墓碑（全局口径，与 SQLite session_purge_expired_local_deletes 一致）。
    let purged = store
        .session_purge_expired_local_deletes(wxlike_core::types::now_ms())
        .await
        .unwrap();
    assert!(purged >= 1, "至少清掉本用例播种的过期墓碑");

    cleanup_conv_local(&store, &tag).await;
    cleanup(&store, &tag).await;
}

/// 对不存在的会话标记未读：投影缺失统一返回 BadOwner（对齐 SQLite）。
#[tokio::test]
async fn postgres_session_mark_unread_unknown_conversation_is_bad_owner() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 标记未读错误路径测试");
        return;
    };
    let err = store
        .session_mark_unread("bob", &format!("{tag}-missing"))
        .await
        .expect_err("missing projection must error");
    assert!(
        matches!(err, PgMessageError::BadOwner(_)),
        "期望 BadOwner，实际: {err:?}"
    );

    cleanup(&store, &tag).await;
}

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
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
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
