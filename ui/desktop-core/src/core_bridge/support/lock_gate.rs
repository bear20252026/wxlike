//! P2-7：应用锁对事件订阅（`core_subscribe`）与实时推送（`emit_core`）通道的闸门。
//!
//! 锁真值与 `core_dispatch` 共用 [`CoreState::is_locked`]（见 `support/state.rs`），
//! 本模块不另造一份锁状态。协议上事件流只有一条 `core` 流（[`EVENT_STREAM_ID`]），
//! 流内按 `event_type` 区分业务，因此锁定态的“允许流”按事件类型白名单实现：
//!
//! * **实时推送**（[`event_allowed_while_locked`]）：锁定时只放行锁屏/登录必需的
//!   `session.state` / `qr.state` / `app.connection`；其余事件（消息、会话、好友、
//!   钱包、内容、群成员等）照常写内存 journal 与 SQLite 持久化，但不 `app.emit`，
//!   解锁后可按游标经 `subscribe` 补发，不丢数据。
//! * **订阅补发**（[`locked_subscribe_reply`]）：锁定态 `core_subscribe` 不回放
//!   journal/持久化历史、不推进补发去重水位；回执 `gap=true, reason="locked"` 并
//!   原样回显调用方游标，解锁后重订阅可从原游标补齐（前端既有 gap/refetch 状态机
//!   无需改动）。
//!
//! 白名单 fail-closed：未登记的事件类型锁定时一律不推送。

use serde_json::{json, Value};

use super::*;

/// 锁定态仍允许实时推送到 webview 的事件类型（锁屏/登录/连接状态，不含业务内容）。
///
/// - `session.state`：锁屏遮罩与账号投影（`security.lock`/`unlock`/`restore` 都发它）；
/// - `qr.state`：扫码登录流程事件（审计 P2-7 明确允许的锁屏必需流）；
/// - `app.connection`：服务器连接状态（`app.connection.status`/`reconnect` 在锁策略允许表内）。
pub(crate) const LOCKED_LIVE_EVENT_ALLOWLIST: &[&str] =
    &["session.state", "qr.state", "app.connection"];

/// 锁定态订阅回执的 gap reason（前端 `cursor.ts` 按 reason 记录并走既有 refetch）。
pub(crate) const LOCKED_SUBSCRIBE_REASON: &str = "locked";

/// 锁定态实时事件是否允许下发 webview；fail-closed（不在白名单即拒绝）。
pub(crate) fn event_allowed_while_locked(event_type: &str) -> bool {
    LOCKED_LIVE_EVENT_ALLOWLIST.contains(&event_type)
}

/// 锁定态 `core_subscribe` 的安全回执：零历史补发、游标不推进、gap 显式标记。
///
/// 复用 [`subscribe_reply`] 的标准回执形状（前端 `parseResumeAck` 要求 cursor/head/
/// replayed_from/replayed_to 字段齐全），仅把 cursor 覆盖为调用方原游标并加 `locked`
/// 标记；[`Replay::missing`] 保证 `replayed=0` 且带标准 refetch 清单。
pub(crate) fn locked_subscribe_reply(core: &CoreState, head: u64, incoming: &Value) -> Value {
    let mut reply = subscribe_reply(core, head, Replay::missing(head, LOCKED_SUBSCRIBE_REASON));
    reply["cursor"] = locked_reply_cursor(core, incoming, head);
    reply["locked"] = json!(true);
    reply
}

/// 锁定态回执游标：合法 `At` 游标原样回显（解锁后可从该位点补发）；
/// 冷订阅/畸形游标给当前 head 基线（与正常冷订阅语义一致）。
fn locked_reply_cursor(core: &CoreState, incoming: &Value, head: u64) -> Value {
    match parse_cursor(core, incoming) {
        Resume::At { token, .. } => {
            json!({ "stream_id": EVENT_STREAM_ID, "cursor": token })
        }
        Resume::Fresh | Resume::Invalid => {
            json!({ "stream_id": EVENT_STREAM_ID, "cursor": core.cursor_at(head) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_live_allowlist_is_fail_closed() {
        // 锁屏/登录/连接必需流放行。
        for event_type in ["session.state", "qr.state", "app.connection"] {
            assert!(
                event_allowed_while_locked(event_type),
                "锁定态应放行锁屏必需事件 {event_type}"
            );
        }
        // 消息/会话/好友/资金/内容等业务事件与未知类型一律拒绝。
        for event_type in [
            "message.created",
            "message.updated",
            "conversation.upsert",
            "unread.updated",
            "contact.updated",
            "group.members.updated",
            "preferences.updated",
            "search.invalidated",
            "commerce.transfer.create",
            "secret.session.exit_cleared",
            "platform.shortcut",
            "unknown.event",
        ] {
            assert!(
                !event_allowed_while_locked(event_type),
                "锁定态必须拒绝敏感/未知事件 {event_type}"
            );
        }
    }
}
