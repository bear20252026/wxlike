//! #544 跨边界质量治理 · message 域自然重构的行为回归测试。
//!
//! 覆盖被抽取/合并的步骤：本地历史合并去重与水位、按年龄清理、会话偏好幂等、
//! 列表作用域上限、批量操作部分失败汇总、标记未读的缺失会话分支。
//! 不依赖内部实现；注入错误行为时测试应变红。

use wxlike_message::{
    BodyKind, ConversationFilter, ConversationScope, LocalHistoryRow, MessageStore, OwnerType,
    PrefField, SubmitRecipient, SubmitRequest,
};

fn store() -> MessageStore {
    MessageStore::open(None).expect("in-memory message store")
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
    let recipients = vec![SubmitRecipient::member("bob")];
    s.submit(&SubmitRequest {
        owner: (OwnerType::Group, conv),
        sender: "alice",
        sender_device: "dev-alice",
        idempotency_key: &format!("{conv}-{seq}"),
        msg_id: &format!("{conv}-m{seq}"),
        type_id: "text",
        payload: text,
        body_kind: BodyKind::Plain,
        recipients: &recipients,
        forward_of: None,
    })
    .expect("submit message");
}

#[test]
fn merge_dedups_replay_and_rejects_invalid_row() {
    let s = store();
    let rows = vec![
        history_row("c1", "m1", 1, "a", 1000),
        history_row("c1", "m2", 2, "b", 1001),
    ];
    let first = s.local_history_merge(&rows).expect("merge");
    assert_eq!(
        (first.inserted, first.duplicated, first.cursor_seq),
        (2, 0, 2)
    );

    // 重放同一批：全部去重，水位不回退。
    let replay = s.local_history_merge(&rows).expect("replay merge");
    assert_eq!((replay.inserted, replay.duplicated), (0, 2));

    // 跨会话批次：cursor_seq 取全局最大 seq。
    let other = vec![history_row("c2", "m3", 5, "c", 2000)];
    let cross = s.local_history_merge(&other).expect("cross merge");
    assert_eq!(cross.inserted, 1);
    assert_eq!(cross.cursor_seq, 5);

    // 缺 conv_id/msg_id 的行被拒绝（validate_history_row）。
    let bad = vec![history_row("", "m9", 1, "x", 1000)];
    assert!(s.local_history_merge(&bad).is_err());
}

#[test]
fn purge_deletes_old_by_age_and_keeps_recent() {
    let s = store();
    let now_ms = 2_000_000_000_000u64; // 2033-05，固定时钟避免依赖真实时间
    let rows = vec![
        history_row("c1", "old", 1, "old", now_ms - 400 * 86_400_000),
        history_row("c1", "new", 2, "new", now_ms - 1000),
    ];
    s.local_history_merge(&rows).expect("merge");

    let report = s.local_history_purge(now_ms).expect("purge");
    assert!(
        report.deleted_by_age >= 1,
        "old row should be deleted by age"
    );
    assert_eq!(report.remaining, 1);

    let page = s.local_history_page("c1", 0, 10).expect("page");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].msg_id, "new");
}

#[test]
fn conversation_pref_is_idempotent_and_rejects_missing_conversation() {
    let s = store();
    send_one(&s, "g-pref", 1, "hi");

    let first = s
        .set_conversation_pref("bob", "g-pref", PrefField::Pinned, true)
        .expect("pin");
    assert_eq!(first.version, 1);

    // 同值重复设置：幂等，version 不递增（pref_value_unchanged）。
    let again = s
        .set_conversation_pref("bob", "g-pref", PrefField::Pinned, true)
        .expect("pin again");
    assert_eq!(again.version, 1);

    // 改值：version 递增。
    let off = s
        .set_conversation_pref("bob", "g-pref", PrefField::Pinned, false)
        .expect("unpin");
    assert_eq!(off.version, 2);

    // 投影不存在：BadOwner（ensure_conversation_exists_tx）。
    assert!(s
        .set_conversation_pref("bob", "missing", PrefField::Pinned, true)
        .is_err());
}

#[test]
fn list_scope_rejects_too_many_ids() {
    let s = store();
    let ids: Vec<String> = (0..401).map(|i| format!("c{i}")).collect();
    let scope = ConversationScope::Only(&ids);
    let err = s
        .conversations("bob", scope, ConversationFilter::default(), None, 200)
        .unwrap_err();
    assert!(err.to_string().contains("scope is too large"));
}

#[test]
fn batch_pref_reports_partial_failure_instead_of_faking_success() {
    let s = store();
    send_one(&s, "g-a", 1, "a");

    let report = s
        .session_batch_pref(
            "bob",
            &["g-a".to_string(), "g-missing".to_string()],
            PrefField::Pinned,
            true,
        )
        .expect("batch pref");
    assert_eq!(report.total, 2);
    assert_eq!(report.succeeded, 1);
    assert_eq!(report.failed, 1);
    assert!(report.results[0].ok);
    assert!(!report.results[1].ok);
    assert!(report.results[1].error.is_some());
}

#[test]
fn mark_unread_missing_conversation_errors() {
    let s = store();
    // projection_head_seq_tx 返回 None → BadOwner，而不是 panic 或静默成功。
    assert!(s.session_mark_unread("bob", "no-such-conv").is_err());
}
