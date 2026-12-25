//! #571 方向 2「PG 消息仓储余项」的 SQLite 端口等价测试。
//!
//! 覆盖经 [`wxlike_message::MessageStorePort`] 对象安全端口暴露的余项方法：
//! `changes` 事件流、`withdraw_as` 代撤、`withdraw_within` 时间窗、
//! `append_member_change` / `member_head_version` / `member_changes_since`
//! 成员入账、`clear_local_history` 清空水位。SQLite 实现是这些语义的参考基准，
//! PG 侧 env-gated 用例见 `postgres_message_store.rs` 尾部 `postgres_rest_*`。
//!
//! 每个用例独立内存库，互不干扰；不依赖真实 PG / 网络。

use std::sync::Arc;

use wxlike_message::{
    ConversationCursor, ConversationFilter, ConversationScope, MailError, MessageStore,
    MessageStorePort, MessageStorePortError, OwnerType, SyncDirective,
};

#[tokio::test]
async fn sqlite_port_changes_order_pagination_and_incremental() {
    let store = MessageStore::open(None).unwrap();
    let owner = (OwnerType::Group, "rest-changes");
    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("c{i}"), "{}")
            .unwrap();
    }
    let port: Arc<dyn MessageStorePort> = Arc::new(store);
    for i in 1..=3u64 {
        port.withdraw(owner, &format!("c{i}"), "alice")
            .await
            .expect("author withdraw");
    }

    // 全量升序、未满页无游标，字段对齐 MailChange。
    let (all, next) = port.changes(owner, 0, 10).await.expect("changes all");
    assert_eq!(all.len(), 3);
    assert_eq!(next, None);
    assert_eq!(
        all.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert!(all.iter().all(|c| c.kind == "recall" && c.actor == "alice"));
    assert_eq!(all[0].msg_id, "c1");

    // 满页游标 + 续拉。
    let (page1, cursor) = port.changes(owner, 0, 2).await.expect("page1");
    assert_eq!(
        page1.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(cursor, Some(2));
    let (page2, cursor2) = port
        .changes(owner, cursor.unwrap(), 2)
        .await
        .expect("page2");
    assert_eq!(page2.iter().map(|c| c.version).collect::<Vec<_>>(), vec![3]);
    assert_eq!(cursor2, None);

    // 增量 since_version 严格大于。
    let (delta, _) = port.changes(owner, 1, 10).await.expect("delta");
    assert_eq!(
        delta.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![2, 3]
    );

    // 空流返回空 Vec + None。
    let empty_owner = (OwnerType::Group, "rest-changes-empty");
    let (empty, none) = port.changes(empty_owner, 0, 10).await.expect("empty");
    assert!(empty.is_empty());
    assert_eq!(none, None);
}

#[tokio::test]
async fn sqlite_port_withdraw_as_bypasses_author_and_records_actor() {
    let store = MessageStore::open(None).unwrap();
    let owner = (OwnerType::Group, "rest-was");
    store.append(owner, "alice", "text", "w1", "{}").unwrap();
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());

    // 非作者 mod 代撤成功（端口层不校验作者，权限归调用方）。
    port.withdraw_as(owner, "w1", "mod")
        .await
        .expect("moderator withdraw_as");

    let (mails, _) = port.fetch(owner, 0, 10).await.unwrap();
    assert!(mails.iter().any(|m| m.msg_id == "w1" && m.withdrawn));
    let (changes, _) = port.changes(owner, 0, 10).await.unwrap();
    assert_eq!(changes[0].actor, "mod");
    assert_eq!(changes[0].kind, "recall");

    // 重复代撤 / 不存在消息均 WithdrawRefused。
    let repeat = port
        .withdraw_as(owner, "w1", "mod")
        .await
        .expect_err("repeat");
    assert!(matches!(
        repeat,
        MessageStorePortError::Sqlite(MailError::WithdrawRefused)
    ));
    let ghost = port
        .withdraw_as(owner, "ghost", "mod")
        .await
        .expect_err("ghost");
    assert!(matches!(
        ghost,
        MessageStorePortError::Sqlite(MailError::WithdrawRefused)
    ));
}

#[tokio::test]
async fn sqlite_port_withdraw_within_window_success_and_elapsed() {
    let store = MessageStore::open(None).unwrap();
    let owner = (OwnerType::Group, "rest-win");
    store.append(owner, "alice", "text", "ok", "{}").unwrap();
    store.append(owner, "alice", "text", "old", "{}").unwrap();
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());

    // 窗口内成功。
    port.withdraw_within(owner, "ok", "alice", Some(60_000))
        .await
        .expect("within window");

    // 超窗：sleep 后 1ms 窗口 → RecallWindowElapsed(age)，消息不撤回。
    std::thread::sleep(std::time::Duration::from_millis(5));
    let err = port
        .withdraw_within(owner, "old", "alice", Some(1))
        .await
        .expect_err("window elapsed");
    match err {
        MessageStorePortError::Sqlite(MailError::RecallWindowElapsed(age)) => {
            assert!(age >= 1, "age={age}");
        }
        other => panic!("期望 RecallWindowElapsed，实际 {other:?}"),
    }
    let (mails, _) = port.fetch(owner, 0, 10).await.unwrap();
    let old = mails.iter().find(|m| m.msg_id == "old").unwrap();
    assert!(!old.withdrawn);

    // 非作者优先 WithdrawRefused（作者校验先于窗口）。
    let forged = port
        .withdraw_within(owner, "old", "mallory", Some(60_000))
        .await
        .expect_err("non-author refused");
    assert!(matches!(
        forged,
        MessageStorePortError::Sqlite(MailError::WithdrawRefused)
    ));
}

#[tokio::test]
async fn sqlite_port_member_log_append_head_and_since() {
    let store = MessageStore::open(None).unwrap();
    let owner = (OwnerType::Group, "rest-member");
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());

    assert_eq!(port.member_head_version(owner).await.unwrap(), 0);
    assert_eq!(
        port.append_member_change(owner, "join", "u1", "{}")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        port.append_member_change(owner, "leave", "u1", "{}")
            .await
            .unwrap(),
        2
    );
    assert_eq!(port.member_head_version(owner).await.unwrap(), 2);

    let delta = port.member_changes_since(owner, 1, 10).await.unwrap();
    assert_eq!(delta.len(), 1);
    assert_eq!(delta[0].version, 2);
    assert_eq!(delta[0].kind, "leave");
    assert_eq!(delta[0].user_id, "u1");
    assert_eq!(delta[0].payload, "{}");

    // limit 截断到 1。
    let first = port.member_changes_since(owner, 0, 1).await.unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].version, 1);
}

#[tokio::test]
async fn sqlite_port_clear_local_history_monotonic_and_unread() {
    let store = MessageStore::open(None).unwrap();
    let conv = "rest-clear";
    let owner = (OwnerType::Group, conv);
    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("m{i}"), "{}")
            .unwrap();
    }
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());

    // bob 清空到 2：unread = 3 - 2 = 1。
    assert_eq!(port.clear_local_history("bob", conv, 2).await.unwrap(), 2);
    let page = port
        .conversations(
            "bob",
            ConversationScope::All,
            ConversationFilter::all(),
            None::<&ConversationCursor>,
            10,
        )
        .await
        .unwrap();
    let row = page.items.iter().find(|r| r.conv_id == conv).unwrap();
    assert_eq!(row.cleared_before_seq, 2);
    assert_eq!(row.unread, 1);

    // 单调：旧水位 1 不回退；超头 99 clamp 到 3，unread 归零。
    assert_eq!(port.clear_local_history("bob", conv, 1).await.unwrap(), 2);
    assert_eq!(port.clear_local_history("bob", conv, 99).await.unwrap(), 3);
    let page2 = port
        .conversations(
            "bob",
            ConversationScope::All,
            ConversationFilter::all(),
            None::<&ConversationCursor>,
            10,
        )
        .await
        .unwrap();
    let row2 = page2.items.iter().find(|r| r.conv_id == conv).unwrap();
    assert_eq!(row2.cleared_before_seq, 3);
    assert_eq!(row2.unread, 0);

    // carol 视图隔离：无清空水位，unread=3。
    let page_c = port
        .conversations(
            "carol",
            ConversationScope::All,
            ConversationFilter::all(),
            None::<&ConversationCursor>,
            10,
        )
        .await
        .unwrap();
    let row_c = page_c.items.iter().find(|r| r.conv_id == conv).unwrap();
    assert_eq!(row_c.cleared_before_seq, 0);
    assert_eq!(row_c.unread, 3);

    // 投影缺失 → BadOwner。
    let missing = port
        .clear_local_history("bob", "rest-clear-nope", 1)
        .await
        .expect_err("missing projection rejected");
    assert!(matches!(
        missing,
        MessageStorePortError::Sqlite(MailError::BadOwner(_))
    ));
}

#[tokio::test]
async fn sqlite_port_sender_snapshot_and_sync_plan() {
    let store = MessageStore::open(None).unwrap();
    let owner = (OwnerType::Group, "rest-snap");
    store.append(owner, "alice", "text", "m1", "{}").unwrap();
    let port: Arc<dyn MessageStorePort> = Arc::new(store);

    assert_eq!(
        port.sender_of(owner, "m1").await.unwrap(),
        Some("alice".to_string())
    );
    assert_eq!(port.sender_of(owner, "missing").await.unwrap(), None);

    // 全量重建：重复输入幂等、覆盖旧名单。
    port.reset_member_snapshot(owner, &["carol".into(), "bob".into(), "carol".into()])
        .await
        .unwrap();
    let mut members = port.members(owner).await.unwrap();
    members.sort();
    assert_eq!(members, vec!["bob".to_string(), "carol".to_string()]);
    port.reset_member_snapshot(owner, &["alice".into()])
        .await
        .unwrap();
    assert_eq!(
        port.members(owner).await.unwrap(),
        vec!["alice".to_string()]
    );

    // 五层同步：无日志 UpToDate；有日志按摘要版本给增量；反向版本断裂全量。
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
}
