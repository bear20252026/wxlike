//! #571 方向 2 SQLite 侧等价对照：`conversations` 的设备本地语义字段
//! （`manual_unread` 手动未读基线叠加、`local_delete_status` / `recover_until_ms`
//! 本机删除恢复窗口过滤）。
//!
//! PG 侧 env-gated 用例在 `postgres_msg_concurrency.rs`（M030 两表 JOIN 读）；本文件用
//! 内存 SQLite 固定同一套可观察语义，离线即可跑，作为 PG 实现的对照基线。
//! 行为与 `crates/message/src/conversations.rs` 的 `list_page_query` /
//! `row_to_conversation` 及 `session_manage.rs` 对齐。

use wxlike_message::{
    BodyKind, ConversationFilter, ConversationScope, MessageStore, OwnerType, SubmitRecipient,
    SubmitRequest,
};

fn store() -> MessageStore {
    MessageStore::open(None).unwrap()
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

fn find_row<'a>(
    page: &'a wxlike_message::ConversationPage,
    conv: &str,
) -> &'a wxlike_message::ConversationRow {
    page.items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row")
}

#[test]
fn sqlite_conversations_manual_unread_baseline_overlay_and_clear() {
    let s = store();
    send_one(&s, "c1", 1, "hi");

    // head=1：标记未读把基线压到 head-1=0，manual_unread = 1-0 = 1。
    let forced = s.session_mark_unread("bob", "c1").unwrap();
    assert_eq!(forced, 1);

    let page = s
        .conversations(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
        )
        .unwrap();
    let row = find_row(&page, "c1");
    assert_eq!(row.manual_unread, 1);
    assert!(row.unread >= 1, "手动基线差值应叠加进总未读");

    // 清除手动标记后 manual_unread 归零。
    s.session_clear_unread_flag("bob", "c1").unwrap();
    let page = s
        .conversations(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
        )
        .unwrap();
    assert_eq!(find_row(&page, "c1").manual_unread, 0);
}

#[test]
fn sqlite_conversations_local_delete_hidden_default_visible_managed_and_restore() {
    let s = store();
    send_one(&s, "c1", 1, "hi");

    let state = s.session_delete_local("bob", "c1").unwrap();
    assert_eq!(state.status, "deleted");
    assert!(state.recover_until_ms > state.deleted_at_ms);

    // 默认 conversations（include_deleted=false）隐藏恢复窗口内的墓碑。
    let page = s
        .conversations(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
        )
        .unwrap();
    assert!(
        page.items.iter().all(|r| r.conv_id != "c1"),
        "窗口内本机删除会话不得出现在默认列表"
    );

    // 回收站（conversations_managed, include_deleted=true）可见，带状态与恢复时间。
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
    let bin_row = find_row(&bin, "c1");
    assert_eq!(bin_row.local_delete_status.as_deref(), Some("deleted"));
    assert!(bin_row.recover_until_ms.is_some());

    // 恢复后默认列表重新可见，状态为 restored；再次恢复是幂等 no-op。
    assert!(s.session_restore_local("bob", "c1").unwrap());
    let page = s
        .conversations(
            "bob",
            ConversationScope::All,
            ConversationFilter::default(),
            None,
            50,
        )
        .unwrap();
    let row = find_row(&page, "c1");
    assert_eq!(row.local_delete_status.as_deref(), Some("restored"));
    assert!(!s.session_restore_local("bob", "c1").unwrap());
}

#[test]
fn sqlite_restore_after_expired_tombstone_is_purged_returns_false() {
    let s = store();
    send_one(&s, "c1", 1, "hi");

    // 删除 → 恢复 → 再删除：已恢复后再删视为一次新删除，恢复窗口重置。
    let first = s.session_delete_local("bob", "c1").unwrap();
    assert_eq!(first.status, "deleted");
    assert!(s.session_restore_local("bob", "c1").unwrap());
    let again = s.session_delete_local("bob", "c1").unwrap();
    assert_eq!(again.status, "deleted");
    assert!(again.recover_until_ms >= first.recover_until_ms);

    // 用未来时间物理清理已过恢复窗口的墓碑（与 session_purge_expired_local_deletes 同口径）。
    let future = wxlike_core::types::now_ms() + 7 * 24 * 3600 * 1000 + 1;
    let purged = s.session_purge_expired_local_deletes(future).unwrap();
    assert!(purged >= 1, "应清掉本用例播种的过期墓碑");

    // 墓碑已物理删除：restore 视为“从未删除”，返回 false 且不复活。
    assert!(
        !s.session_restore_local("bob", "c1").unwrap(),
        "过期墓碑被清理后 restore 必须是幂等 no-op"
    );
}
