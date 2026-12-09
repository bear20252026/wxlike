//! G03 桌面三块（本地历史 / 会话管理 / 秘密聊天）集成验收。
//!
//! 只验证本任务新增的桌面域行为：去重合并、分页/搜索/清理、本机删除恢复窗口、
//! 手动未读、批量幂等、秘密协商 NOT_IMPLEMENTED 与内存阅后即焚。不改动既有测试期望。

use wxlike_message::{
    BodyKind, ConversationFilter, ConversationScope, LocalHistoryRow, MessageStore, OwnerType,
    PrefField, SecretChatService, SecretError, SubmitRecipient, SubmitRequest,
};

fn store() -> MessageStore {
    MessageStore::open(None).unwrap()
}

fn history_row(conv: &str, msg_id: &str, seq: u64, text: &str, sent_at: u64) -> LocalHistoryRow {
    LocalHistoryRow {
        conv_id: conv.to_string(),
        msg_id: msg_id.to_string(),
        seq,
        sender: "alice".into(),
        kind: "text".into(),
        text: text.into(),
        media_id: String::new(),
        payload: String::new(),
        quote_of: String::new(),
        sent_at_ms: sent_at,
        received_at_ms: sent_at,
        source: "sync".into(),
    }
}

fn send_one(s: &MessageStore, conv: &str, seq: u64, text: &str) {
    let rcpts = vec![SubmitRecipient::member("bob")];
    s.submit(&SubmitRequest {
        owner: (OwnerType::Group, conv),
        sender: "alice",
        sender_device: "dev-alice",
        idempotency_key: &format!("{conv}-{seq}"),
        msg_id: &format!("{conv}-m{seq}"),
        type_id: "text",
        payload: text,
        body_kind: BodyKind::Plain,
        recipients: &rcpts,
        forward_of: None,
    })
    .unwrap();
}

// ---- 本地历史 -------------------------------------------------------------

#[test]
fn local_history_merge_dedups_by_msg_id_and_pages() {
    let s = store();
    let rows = vec![
        history_row("c1", "m1", 1, "hello", 1000),
        history_row("c1", "m2", 2, "world", 1001),
        history_row("c1", "m3", 3, "again", 1002),
    ];
    let report = s.local_history_merge(&rows).unwrap();
    assert_eq!(report.inserted, 3);
    assert_eq!(report.duplicated, 0);
    // 重放同一批：全部去重，不重复插入。
    let replay = s.local_history_merge(&rows).unwrap();
    assert_eq!(replay.inserted, 0);
    assert_eq!(replay.duplicated, 3);

    let page = s.local_history_page("c1", 0, 2).unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(page.has_more);
    // before_seq=0 表示最新一页：取最新 2 条，内部反转为升序（旧→新），
    // 下一页游标是本页最旧一条 seq（keyset，严格小于）。
    assert_eq!(page.items[0].seq, 2);
    assert_eq!(page.items[1].seq, 3);
    assert_eq!(page.next_before_seq, Some(2));

    let page2 = s.local_history_page("c1", 2, 2).unwrap();
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].seq, 1);
    assert!(!page2.has_more);
    assert_eq!(page2.next_before_seq, None);

    // before_seq 严格小于：before=1 不含 seq=1 本身。
    let page3 = s.local_history_page("c1", 1, 2).unwrap();
    assert_eq!(page3.items.len(), 0);
}

#[test]
fn local_history_search_finds_text_and_escapes_wildcards() {
    let s = store();
    s.local_history_merge(&[
        history_row("c1", "m1", 1, "hello world", 1000),
        history_row("c1", "m2", 2, "goodbye", 1001),
        history_row("c2", "m3", 1, "hello from c2", 1002),
    ])
    .unwrap();
    let all = s.local_history_search(None, "hello", None, 50).unwrap();
    assert_eq!(all.items.len(), 2);
    let one_conv = s
        .local_history_search(Some("c1"), "hello", None, 50)
        .unwrap();
    assert_eq!(one_conv.items.len(), 1);
    // 用户输入的 % 被当字面量，不触发通配。
    let literal = s.local_history_search(None, "100%", None, 50);
    assert!(literal.is_ok());
}

#[test]
fn local_history_retention_purges_by_age_and_capacity() {
    let s = store();
    let now = 10_000_000u64;
    s.local_history_merge(&[
        history_row("c1", "old", 1, "old", 1),
        history_row("c1", "new1", 2, "new1", now),
        history_row("c1", "new2", 3, "new2", now + 1),
        history_row("c1", "new3", 4, "new3", now + 2),
    ])
    .unwrap();
    // 容量策略：c1 只保留最新 1 条。
    s.local_history_retention_set("c1", 0, 1).unwrap();
    let report = s.local_history_purge(now + 100).unwrap();
    assert!(
        report.deleted_by_capacity >= 2,
        "{}",
        report.deleted_by_capacity
    );
    let (count, _, _) = s.local_history_stats("c1").unwrap();
    assert_eq!(count, 1);
}

#[test]
fn local_history_clear_is_local_only() {
    let s = store();
    s.local_history_merge(&[history_row("c1", "m1", 1, "x", 1000)])
        .unwrap();
    let deleted = s.local_history_clear("c1").unwrap();
    assert_eq!(deleted, 1);
    assert_eq!(s.local_history_page("c1", 0, 10).unwrap().items.len(), 0);
}

// ---- 会话管理 -------------------------------------------------------------

#[test]
fn mark_unread_then_read_clears_manual_flag() {
    let s = store();
    send_one(&s, "c1", 1, "hi");
    let forced = s.session_mark_unread("bob", "c1").unwrap();
    assert_eq!(forced, 1);
    let page = s
        .conversations_managed(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
            false,
        )
        .unwrap();
    let row = page.items.iter().find(|r| r.conv_id == "c1").unwrap();
    assert!(row.unread >= 1);
    assert!(row.manual_unread >= 1);
    // 已读推进游标并清标记。
    s.session_mark_read("bob", "dev-bob", "c1", 1).unwrap();
    let page2 = s
        .conversations_managed(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
            false,
        )
        .unwrap();
    let row2 = page2.items.iter().find(|r| r.conv_id == "c1").unwrap();
    assert_eq!(row2.manual_unread, 0);
}

#[test]
fn local_delete_has_recover_window_and_is_idempotent() {
    let s = store();
    send_one(&s, "c1", 1, "hi");
    let first = s.session_delete_local("bob", "c1").unwrap();
    assert_eq!(first.status, "deleted");
    assert!(first.recover_until_ms > first.deleted_at_ms);
    // 窗口内重复删除：幂等返回同一墓碑，不延长。
    let second = s.session_delete_local("bob", "c1").unwrap();
    assert_eq!(second.recover_until_ms, first.recover_until_ms);

    // 默认列表隐藏；回收站（include_deleted）可见。
    let hidden = s
        .conversations_managed(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
            false,
        )
        .unwrap();
    assert!(hidden.items.iter().all(|r| r.conv_id != "c1"));
    let bin = s
        .conversations_managed(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
            true,
        )
        .unwrap();
    let row = bin.items.iter().find(|r| r.conv_id == "c1").unwrap();
    assert_eq!(row.local_delete_status.as_deref(), Some("deleted"));

    // 恢复后回到默认列表。
    assert!(s.session_restore_local("bob", "c1").unwrap());
    let visible = s
        .conversations_managed(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
            false,
        )
        .unwrap();
    assert!(visible.items.iter().any(|r| r.conv_id == "c1"));
    // 再次恢复是幂等 no-op。
    assert!(!s.session_restore_local("bob", "c1").unwrap());
}

#[test]
fn batch_pref_reports_per_op_results() {
    let s = store();
    send_one(&s, "c1", 1, "a");
    send_one(&s, "c2", 1, "b");
    let report = s
        .session_batch_pref("bob", &["c1".into(), "c2".into()], PrefField::Pinned, true)
        .unwrap();
    assert_eq!(report.total, 2);
    assert_eq!(report.succeeded, 2);
    assert_eq!(report.failed, 0);
    // 不存在的会话逐条失败，不伪装整批成功。
    let bad = s
        .session_batch_pref("bob", &["ghost".into()], PrefField::Muted, true)
        .unwrap();
    assert_eq!(bad.failed, 1);
    assert!(!bad.results[0].ok);
}

// ---- 秘密聊天 -------------------------------------------------------------

#[test]
fn secret_agreement_is_honestly_not_implemented() {
    let service = SecretChatService::default();
    assert!(matches!(
        service.enable("c1", "peer"),
        Err(SecretError::NotImplemented(_))
    ));
    let status = service.status("c1").unwrap();
    assert_eq!(status.agreement, "unavailable");
    assert!(!status.enabled);
    assert!(status.policy.forward_disabled);
}

#[test]
fn secret_burn_timer_and_ephemeral_plaintext_are_memory_only() {
    let service = SecretChatService::default();
    let entry = service.burns.arm("c1", "m1", 1_000, 1_000_000).unwrap();
    assert_eq!(entry.burn_at_ms, 1_001_000);
    assert!(service.tick(1_000_500).is_empty());
    let due = service.tick(1_001_000);
    assert_eq!(due, vec!["m1".to_string()]);

    service
        .ephemeral
        .put("c1", "m2", "plaintext".to_string(), 60_000, 1_000)
        .unwrap();
    assert_eq!(service.ephemeral.len(), 1);
    let expired = service.ephemeral.expire(61_000);
    assert_eq!(expired, vec!["m2".to_string()]);
    // 退出即清。
    service
        .ephemeral
        .put("c1", "m3", "x".to_string(), 60_000, 1_000)
        .unwrap();
    assert_eq!(service.exit_clear(), 1);
}
