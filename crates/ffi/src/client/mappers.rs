//! 把客户端/服务端 JSON 行映射成移动端可渲染的类型。

use super::*;

pub(super) fn entry_of(task: OutboxTask, state: OutboxState) -> OutboxEntry {
    OutboxEntry {
        // Failed 不会再自动重试，没有"下一次"
        next_retry_at: if state == OutboxState::Pending {
            task.next_retry_at
        } else {
            0
        },
        attempts: i64::from(task.attempts),
        last_error: task.last_error.unwrap_or_default(),
        text: task
            .payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        task_id: task.task_id,
        conv: task.conv_id,
        kind: task.kind,
        state,
    }
}

/// 队列任务变成一条可渲染的消息（只在服务端确认接收后才写进本地库）。
pub(super) fn message_of(task: &OutboxTask, my_id: &str) -> ChatMessage {
    ChatMessage {
        conv: task.conv_id.clone(),
        // 真实 seq 要等服务端信箱分配；这条从历史里回来时按 msg_id 就地更新
        seq: 0,
        msg_id: String::new(),
        sender: my_id.to_string(),
        kind: task.kind.clone(),
        text: task
            .payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        // 图片消息把入队时持久化的 media_id 带进本地占位行，时间线才能渲染图片气泡；
        // 文本消息该字段为空。服务端历史回来后按 msg_id 就地更新。
        media_id: task
            .payload
            .get("media_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        sent_at_ms: wxlike_core::types::now_ms() as i64,
        withdrawn: false,
        mine: true,
    }
}

pub(super) fn view_to_unread(view: &Value) -> UnreadState {
    UnreadState {
        conv: view["conv"].as_str().unwrap_or_default().to_string(),
        owner: view["owner"].as_str().unwrap_or_default().to_string(),
        head_seq: view["head_seq"].as_i64().unwrap_or(0),
        read_seq: view["read_seq"].as_i64().unwrap_or(0),
        unread: view["unread"].as_i64().unwrap_or(0),
    }
}

/// 服务端的一行 → 可渲染的消息。
///
/// "哪种 kind 该显示成什么"是业务规则，写在 Rust：桌面端、网页端、移动端必须
/// 在同一条 recall 上给出同一句话。
pub(super) fn row_to_message(row: &Value, my_id: &str, fallback_conv: &str) -> ChatMessage {
    let kind = row["kind"].as_str().unwrap_or("text").to_string();
    let sender = row["sender"].as_str().unwrap_or_default().to_string();
    let mine = !my_id.is_empty() && sender == my_id;
    let given = row["text"].as_str().unwrap_or_default().to_string();
    let text = match kind.as_str() {
        // 撤回行没有正文（服务端只给 `target`），这里按"谁撤的"补文案
        "recall" if given.is_empty() => {
            if mine {
                "你撤回了一条消息".to_string()
            } else {
                "对方撤回了一条消息".to_string()
            }
        }
        "image" => String::new(),
        // 自定义类型（E2EE、红包…）在 v1 的移动端还没有渲染器：明说，不留空白
        other if given.is_empty() => format!("[{other}]"),
        _ => given,
    };
    ChatMessage {
        conv: row["conv_id"].as_str().unwrap_or(fallback_conv).to_string(),
        seq: row["seq"].as_i64().unwrap_or(0),
        msg_id: row["msg_id"].as_str().unwrap_or_default().to_string(),
        sender,
        kind,
        text,
        media_id: row["media_id"].as_str().unwrap_or_default().to_string(),
        sent_at_ms: row["sent_at_ms"].as_i64().unwrap_or(0),
        withdrawn: row["withdrawn"].as_bool().unwrap_or(false),
        mine,
    }
}

/// 服务端 `conv.list` 的一行 → 本地会话行，带上本地未发计数。
pub(super) fn conversation_row(item: &Value, pending: &HashMap<String, i64>) -> ConversationRow {
    let conv = item["conv"].as_str().unwrap_or_default().to_string();
    ConversationRow {
        kind: item["kind"].as_str().unwrap_or_default().to_string(),
        title: item["title"].as_str().unwrap_or_default().to_string(),
        members: item["members"].as_i64().unwrap_or(0),
        // null / 缺字段 = 没查到，不是"0 条未读"
        unread: item["unread"].as_i64().unwrap_or(-1),
        pending: *pending.get(&conv).unwrap_or(&0),
        conv,
    }
}
