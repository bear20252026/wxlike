//! 浏览器侧的线上信封 → UI/规范事件投影。
//!
//! bincode 帧/信封的编解码与类型定义已收敛到共享 crate [`wxlike_wire`]
//! （`crates/wire`，wasm32 可用）；本模块只保留**浏览器 UI 投影**：
//! 把解码出来的 `Envelope` 映射成核心 `EventEnvelope` 与桌面 UI 的 JSON 形状。
//! 排序/未读/权限仍在服务端，这里不实现业务规则。

use serde_json::{json, Value};

use wxlike_client_core::ports::{event_kind_for, EnvelopeShape};
use wxlike_types::contract::CONTRACT_VERSION;
use wxlike_types::{ConvId, EventEnvelope, EventId, EventKind, Seq};
use wxlike_wire::{Envelope, MsgBody, Receipt};

/// 把线上信封映射成核心/UI 共用的规范事件。
///
/// `self_user` 来自 `HelloAck`，用于把 UI 的消息方向标成 `out`/`in`。映射规则
/// 与 `crates/client-native/src/realtime.rs` 一致，避免两个客户端各写一套。
#[must_use]
pub fn envelope_to_event(env: &Envelope, self_user: Option<&str>) -> Option<EventEnvelope> {
    // typing 是瞬态控制帧，不进状态机。
    if matches!(&env.body, MsgBody::Custom { kind, .. } if kind == "typing") {
        return None;
    }
    let event_id = event_id_for(env);
    let conv = ConvId::parse(env.conv_id.clone()).ok();
    let payload = ui_message(env, self_user);
    Some(EventEnvelope {
        event_id,
        seq: Seq::new(env.seq),
        conv,
        kind: event_kind_for(&WebEnvelope(env)),
        payload,
        emitted_at_ms: env.sent_at_ms,
        contract: CONTRACT_VERSION,
    })
}

fn event_id_for(env: &Envelope) -> EventId {
    let raw = if env.msg_id == [0u8; 16] {
        format!("{}:{}", env.conv_id, env.seq)
    } else {
        hex(&env.msg_id)
    };
    EventId::parse(raw).unwrap_or_default()
}

/// 浏览器侧 `Envelope` 的只读适配器。
///
/// `EnvelopeShape`（wxlike-client-core）与 `Envelope`（wxlike-wire）都是外部
/// 类型，按孤儿规则不能在 client-web crate 直接为 `Envelope` 实现该 trait；
/// 这一层新类型只做字段转发，映射规则仍只有 `event_kind_for` 一份（与
/// `crates/client-native/src/realtime.rs` 的 `NativeEnvelope` 同构）。
struct WebEnvelope<'a>(&'a Envelope);

impl EnvelopeShape for WebEnvelope<'_> {
    fn is_read_receipt(&self) -> bool {
        matches!(&self.0.receipt, Some(Receipt::Read { .. }))
    }

    fn is_recall(&self) -> bool {
        matches!(&self.0.body, MsgBody::Recall { .. })
    }

    fn custom_kind(&self) -> Option<&str> {
        match &self.0.body {
            MsgBody::Custom { kind, .. } => Some(kind.as_str()),
            _ => None,
        }
    }
}

/// 把线上信封投影成桌面 UI 的 `ChatMessage` 形状（`core-contract.ts`）。
fn ui_message(env: &Envelope, self_user: Option<&str>) -> Value {
    let body = ui_body(env);
    let direction = if self_user.is_some_and(|me| me == env.sender) {
        "out"
    } else {
        "in"
    };
    json!({
        "msg_id": hex(&env.msg_id),
        "conv_id": env.conv_id,
        "seq": env.seq.to_string(),
        "sender": { "user_id": env.sender, "name": env.sender },
        "direction": direction,
        "body": body,
        "state": "SERVER_ACCEPTED",
        "created_at_ms": iso_ms(env.sent_at_ms),
    })
}

fn ui_body(env: &Envelope) -> Value {
    match &env.body {
        MsgBody::Text(text) => json!({ "kind": "text", "text": text }),
        MsgBody::Bytes(_) => json!({ "kind": "text", "text": "[二进制消息]" }),
        MsgBody::Notice(text) => json!({ "kind": "system", "text": text }),
        MsgBody::Recall { .. } => json!({ "kind": "system", "text": "消息已撤回" }),
        MsgBody::Custom { kind, payload } => ui_custom_body(kind, payload),
    }
}

fn ui_custom_body(kind: &str, payload: &Value) -> Value {
    let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
    match kind {
        "e2ee.dm" => json!({ "kind": "text", "text": "[加密消息]" }),
        "wallet.redpacket" => json!({ "kind": "system", "text": "[红包]" }),
        "wallet.transfer" => json!({ "kind": "system", "text": "[转账]" }),
        "msg.voice" => json!({
            "kind": "voice",
            "media_id": payload.get("media_id").and_then(Value::as_str).unwrap_or(""),
            "duration_ms": payload.get("duration_ms").cloned().unwrap_or(json!(0)),
        }),
        "msg.file" => json!({
            "kind": "file",
            "media_id": payload.get("media_id").and_then(Value::as_str).unwrap_or(""),
            "name": payload.get("name").and_then(Value::as_str).unwrap_or(""),
            "size": payload.get("size").cloned().unwrap_or(json!(0)),
        }),
        "msg.sticker" => json!({
            "kind": "sticker",
            "sticker": payload.get("id").and_then(Value::as_str).unwrap_or(""),
            "media_id": payload.get("media_id").and_then(Value::as_str).unwrap_or(""),
        }),
        "msg.video" => json!({
            "kind": "link",
            "media_id": payload.get("media_id").and_then(Value::as_str).unwrap_or(""),
            "text": payload.get("caption").and_then(Value::as_str).unwrap_or(text),
        }),
        "msg.forward" | "msg.merge" => json!({ "kind": "system", "text": "[转发]" }),
        other => json!({ "kind": "system", "text": format!("[{other}]") }),
    }
}

/// 小写 hex（16 字节 → 32 字符）。
fn hex(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap_or('0'));
        out.push(char::from_digit((byte & 0x0f) as u32, 16).unwrap_or('0'));
    }
    out
}

/// unix ms → ISO-8601 UTC。纯函数，原生测试与 wasm 都可用。
#[must_use]
pub fn iso_ms(ms: u64) -> String {
    const DAYS_TO_CIVIL_EPOCH: i64 = 719_468;
    const ERA_DAYS: i64 = 146_097;
    const ERA_YEAR_DAYS: i64 = 1_460;
    const CENTURY_DAYS: i64 = 36_524;
    const ERA_CENTURY_SHIFT: i64 = 146_096;
    const YEARS_PER_ERA: i64 = 400;
    const MONTHS_PER_ERA_DENOM: i64 = 153;

    let millis = ms as i64;
    let secs = millis.div_euclid(1000);
    let rem = millis.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let z = days + DAYS_TO_CIVIL_EPOCH;
    let era = z.div_euclid(ERA_DAYS);
    let doe = z.rem_euclid(ERA_DAYS);
    let yoe = (doe - doe / ERA_YEAR_DAYS + doe / CENTURY_DAYS - doe / ERA_CENTURY_SHIFT) / 365;
    let y = yoe + era * YEARS_PER_ERA;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / MONTHS_PER_ERA_DENOM;
    let d = doy - (MONTHS_PER_ERA_DENOM * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}.{rem:03}Z")
}

/// 规范 `EventEnvelope` → 桌面 UI 的 `EventEnvelope` 形状（JSON 文本）。
///
/// Rust 侧的字段是 `kind/conv/emitted_at_ms`，TS 侧是
/// `event_type/aggregate_id/server_time_ms`；映射只发生在 WASM 出口。
#[must_use]
pub fn ui_event_json(event: &EventEnvelope) -> String {
    let conv_id = event.conv.as_ref().map(|conv| conv.as_str()).unwrap_or("");
    let seq = event.seq.get();
    serde_json::json!({
        "event_id": event.event_id.as_str(),
        "aggregate_id": conv_id,
        "aggregate_version": "1",
        "event_type": ui_event_type(&event.kind),
        "server_time_ms": iso_ms(event.emitted_at_ms),
        "cursor": { "stream_id": "event", "cursor": seq.to_string() },
        "payload": event.payload,
    })
    .to_string()
}

/// 桌面 UI 的事件类型（`core-contract.ts` 的 `event_type`）。
#[must_use]
pub fn ui_event_type(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::MessageRecalled => "message.updated",
        EventKind::ReadReceipt => "read.receipt",
        EventKind::Typing => "typing",
        EventKind::Presence => "presence",
        EventKind::CallSignal => "call.signal",
        EventKind::MemberChanged => "member.changed",
        EventKind::CursorAdvanced => "cursor.advanced",
        _ => "message.created",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_wire::MsgKind;
    use wxlike_wire::PROTOCOL_VERSION;

    fn text_env() -> Envelope {
        Envelope {
            version: PROTOCOL_VERSION,
            conv_id: "d-alice~bob".into(),
            sender: "u-alice".into(),
            to: vec![],
            seq: 42,
            kind: MsgKind::Text,
            body: MsgBody::Text("hello".into()),
            sent_at_ms: 1_700_000_000_000,
            msg_id: [0xab; 16],
            quote_of: None,
            receipt: None,
        }
    }

    #[test]
    fn text_maps_to_message_event() {
        let event = envelope_to_event(&text_env(), Some("u-alice")).expect("event");
        assert_eq!(event.kind, EventKind::MessageNew);
        assert_eq!(event.seq, Seq::new(42));
        assert_eq!(event.payload["conv_id"], "d-alice~bob");
        assert_eq!(event.payload["direction"], "out");
        assert_eq!(event.payload["body"]["kind"], "text");
        assert_eq!(event.payload["body"]["text"], "hello");
    }

    #[test]
    fn ui_event_json_uses_the_desktop_contract_shape() {
        let event = envelope_to_event(&text_env(), Some("u-alice")).expect("event");
        let json: Value = serde_json::from_str(&ui_event_json(&event)).expect("json");
        assert_eq!(json["event_type"], "message.created");
        assert_eq!(json["aggregate_id"], "d-alice~bob");
        assert_eq!(json["payload"]["msg_id"], hex(&[0xab; 16]));
        assert_eq!(json["payload"]["body"]["text"], "hello");
    }

    #[test]
    fn typing_is_dropped_before_the_ui() {
        let mut env = text_env();
        env.body = MsgBody::Custom {
            kind: "typing".into(),
            payload: json!({}),
        };
        assert!(envelope_to_event(&env, None).is_none());
    }

    #[test]
    fn zero_msg_id_uses_deterministic_conv_seq() {
        let mut env = text_env();
        env.msg_id = [0u8; 16];
        let event = envelope_to_event(&env, None).expect("event");
        assert_eq!(event.event_id.as_str(), "d-alice~bob:42");
    }
}
