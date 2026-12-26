//! 把客户端/服务端 JSON 行映射成移动端可渲染的类型。

use std::fmt::Write as _;

use super::*;
use wxlike_core::{Envelope, MsgBody};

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
        // 回复消息把 quote_of 带进本地占位行；普通消息为空串。
        quote_of: task
            .payload
            .get("quote_of")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        sent_at_ms: wxlike_core::types::now_ms() as i64,
        withdrawn: false,
        mine: true,
        // 语音占位行把入队时的时长/波形带进本地气泡；服务端历史回来后按 msg_id 就地更新。
        duration_ms: task
            .payload
            .get("duration_ms")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        waveform: waveform_from_value(task.payload.get("waveform")),
    }
}

/// 从 JSON 值取波形数组（40 格 0..=100）；缺失/非数组返回空 Vec。
fn waveform_from_value(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|bars| {
            bars.iter()
                .filter_map(|b| b.as_i64())
                .filter(|n| (0..=100).contains(n))
                .collect()
        })
        .unwrap_or_default()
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
    // 服务端 history 线格式是顶层 kind="voice"；实时/同步原始信封可能仍是存储态
    // kind="msg.voice" + payload，这里统一归一化成客户端渲染用的 "voice"。
    let raw_kind = row["kind"].as_str().unwrap_or("text");
    let kind = if raw_kind == wxlike_core::msgmeta::rich_kind::VOICE {
        "voice".to_string()
    } else {
        raw_kind.to_string()
    };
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
        "image" | "voice" => String::new(),
        // 自定义类型（E2EE、红包…）在 v1 的移动端还没有渲染器：明说，不留空白
        other if given.is_empty() => format!("[{other}]"),
        _ => given,
    };
    // 语音元数据：history 平铺在顶层；原始同步信封可能嵌在 payload 里，两处都认。
    let duration_ms = row["duration_ms"]
        .as_i64()
        .or_else(|| row["payload"]["duration_ms"].as_i64())
        .unwrap_or(0);
    let waveform = if row.get("waveform").is_some() {
        waveform_from_value(row.get("waveform"))
    } else {
        waveform_from_value(row["payload"].get("waveform"))
    };
    ChatMessage {
        conv: row["conv_id"].as_str().unwrap_or(fallback_conv).to_string(),
        seq: row["seq"].as_i64().unwrap_or(0),
        msg_id: row["msg_id"].as_str().unwrap_or_default().to_string(),
        sender,
        kind,
        text,
        media_id: row["media_id"]
            .as_str()
            .or_else(|| row["payload"]["media_id"].as_str())
            .unwrap_or_default()
            .to_string(),
        quote_of: row["quote_of"].as_str().unwrap_or_default().to_string(),
        sent_at_ms: row["sent_at_ms"].as_i64().unwrap_or(0),
        withdrawn: row["withdrawn"].as_bool().unwrap_or(false),
        mine,
        duration_ms,
        waveform,
    }
}

/// 服务端下发的原始信封 → 可渲染的消息行（实时推送路径）。
///
/// 瞬态 `high_priority` 帧（typing / rtc-signal / live.*）返回 `None`（不落缓存、
/// 不产生气泡）。普通文本/系统/撤回/富媒体与 `row_to_message` 保持同一套渲染口径。
pub(super) fn envelope_message(env: &Envelope, my_id: &str) -> Option<ChatMessage> {
    if env.is_transient_signal() {
        return None;
    }
    let mine = !my_id.is_empty() && env.sender == my_id;
    let (kind, text, media_id, duration_ms, waveform) = match &env.body {
        MsgBody::Text(text) => (
            "text".to_string(),
            text.clone(),
            String::new(),
            0,
            Vec::new(),
        ),
        MsgBody::Notice(text) => (
            "system".to_string(),
            text.clone(),
            String::new(),
            0,
            Vec::new(),
        ),
        MsgBody::Bytes(_) => (
            "blob".to_string(),
            String::new(),
            String::new(),
            0,
            Vec::new(),
        ),
        MsgBody::Recall { .. } => (
            "recall".to_string(),
            if mine {
                "你撤回了一条消息".to_string()
            } else {
                "对方撤回了一条消息".to_string()
            },
            String::new(),
            0,
            Vec::new(),
        ),
        MsgBody::Custom { kind, payload } => custom_fields(kind, payload),
    };
    Some(ChatMessage {
        conv: env.conv_id.clone(),
        seq: env.seq as i64,
        msg_id: msg_id_hex(&env.msg_id),
        sender: env.sender.clone(),
        kind,
        text,
        media_id,
        quote_of: env.quote_of.map(|id| msg_id_hex(&id)).unwrap_or_default(),
        sent_at_ms: env.sent_at_ms as i64,
        withdrawn: false,
        mine,
        duration_ms,
        waveform,
    })
}

fn custom_fields(kind: &str, payload: &Value) -> (String, String, String, i64, Vec<i64>) {
    let normalized = if kind == wxlike_core::msgmeta::rich_kind::VOICE {
        "voice".to_string()
    } else {
        kind.to_string()
    };
    let text = match normalized.as_str() {
        "voice" | "image" => String::new(),
        _ => payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    };
    let media_id = payload
        .get("media_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let duration_ms = payload
        .get("duration_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let waveform = waveform_from_value(payload.get("waveform"));
    (normalized, text, media_id, duration_ms, waveform)
}

fn msg_id_hex(id: &wxlike_core::MsgId) -> String {
    if id.iter().all(|byte| *byte == 0) {
        return String::new();
    }
    let mut out = String::with_capacity(32);
    for byte in id {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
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
