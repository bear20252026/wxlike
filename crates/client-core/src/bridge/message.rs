//! 消息/会话域的纯形状与键名派生（不持有壳状态、HTTP 客户端或本地库）。
//!
//! 这些函数只做字符串/JSON 形状规整与幂等键、本地持久化键名派生，桌面/Web/移动壳共用同一份。

use serde_json::json;
use serde_json::Value;

// ===== 时间规整（无 chrono，手工 UTC civil date 换算；仅用于展示与排序） =====

/// iso_ms 的 civil-date 算法常量（Howard Hinnant `date_algorithms`）。
const DAYS_TO_CIVIL_EPOCH: i64 = 719_468;
const DAYS_PER_YEAR: i64 = 365;
const ERA_DAYS: i64 = 146_097;
const ERA_YEAR_DAYS: i64 = 1_460;
const CENTURY_DAYS: i64 = 36_524;
const ERA_CENTURY_SHIFT: i64 = 146_096;
const YEARS_PER_ERA: i64 = 400;
const MONTHS_PER_ERA_DENOM: i64 = 153;

/// 毫秒时间戳 → UTC ISO 串（`1970-01-01T00:00:00.000Z` 形状）。
pub fn iso_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    // 1970-01-01 起的 civil date（Howard Hinnant 的算法，无依赖版）
    let z = days + DAYS_TO_CIVIL_EPOCH;
    let era = z.div_euclid(ERA_DAYS);
    let doe = z.rem_euclid(ERA_DAYS);
    let yoe =
        (doe - doe / ERA_YEAR_DAYS + doe / CENTURY_DAYS - doe / ERA_CENTURY_SHIFT) / DAYS_PER_YEAR;
    let y = yoe + era * YEARS_PER_ERA;
    let doy = doe - (DAYS_PER_YEAR * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / MONTHS_PER_ERA_DENOM;
    let d = doy - (MONTHS_PER_ERA_DENOM * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}.{millis:03}Z")
}

// ===== 会话 id 派生 =====

/// 会话类型：`d-` 前缀为直聊，其余为群聊。
pub fn conv_kind(conv_id: &str) -> &'static str {
    if conv_id.starts_with("d-") {
        "direct"
    } else {
        "group"
    }
}

/// 直聊会话的对端（conv 形如 `d-{a}~{b}`，另一端是自己时取空）。
pub fn peer_of(conv_id: &str, me: &str) -> Option<String> {
    let rest = conv_id.strip_prefix("d-")?;
    rest.split('~').find(|p| *p != me).map(str::to_string)
}

/// 消息接收方：直聊取对端；群消息由 hub 按成员表扇出，本地不展开。
pub fn recipients_of(conv_id: &str, me: &str) -> Vec<String> {
    if conv_id.starts_with("d-") {
        peer_of(conv_id, me).into_iter().collect()
    } else {
        Vec::new()
    }
}

/// 会话标题/预览命中宽松查询：在标题与最新预览子串上做不区分大小写匹配。
pub fn conversation_matches_query(conversation: &Value, query: &str) -> bool {
    ["title", "last_preview"].iter().any(|field| {
        conversation[*field]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(query)
    })
}

// ===== 发送幂等键 =====

/// 把请求级幂等键规整为非空字面量；空白键视为缺失（绝不替调用方编造键）。
pub fn messaging_request_idempotency_key(idempotency_key: Option<&str>) -> Option<String> {
    idempotency_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
}

/// 规整发送幂等键：请求级 `idempotency_key` 优先；为空时用 `conv_id + client_msg_id`
/// 派生稳定键（同一条逻辑消息重试仍落到同一键）；两者都为空返回 `None`，调用方必须拒绝。
pub fn messaging_effective_key(
    conv_id: &str,
    client_msg_id: &str,
    idempotency_key: Option<&str>,
) -> Option<String> {
    if let Some(key) = messaging_request_idempotency_key(idempotency_key) {
        return Some(key);
    }
    let client = client_msg_id.trim();
    if client.is_empty() {
        return None;
    }
    Some(format!("messaging.send:{conv_id}:{client}"))
}

// ===== 发送 wire body =====

/// 文本/图片消息的 `POST /api/conv/{conv}/send` JSON body。
pub fn messaging_send_wire_body(
    kind: &str,
    text: &str,
    media_id: &str,
    key: Option<&str>,
) -> Option<Value> {
    let mut wire = serde_json::Map::new();
    match kind {
        "text" => {
            wire.insert("kind".to_string(), json!("text"));
            wire.insert("text".to_string(), json!(text));
        }
        "image" => {
            wire.insert("kind".to_string(), json!("image"));
            wire.insert("media_id".to_string(), json!(media_id));
        }
        _ => return None,
    }
    if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        wire.insert("idempotency_key".to_string(), json!(key));
    }
    Some(Value::Object(wire))
}

/// 富消息（voice/file/sticker）的 `POST /api/conv/{conv}/send` JSON body。
/// 字段与服务端 `SendBody` 对齐；键同样只放在 body 里，空白键不写入。
pub fn messaging_send_rich_wire_body(kind: &str, body: &Value, key: Option<&str>) -> Option<Value> {
    let mut wire = serde_json::Map::new();
    wire.insert("kind".to_string(), json!(kind));
    match kind {
        "voice" => {
            for field in ["media_id", "duration_ms", "waveform"] {
                if let Some(value) = body.get(field) {
                    wire.insert(field.to_string(), value.clone());
                }
            }
        }
        "file" => {
            for field in ["media_id", "name", "size", "sha256"] {
                if let Some(value) = body.get(field) {
                    wire.insert(field.to_string(), value.clone());
                }
            }
        }
        "sticker" => {
            if let Some(media_id) = body.get("media_id") {
                wire.insert("media_id".to_string(), media_id.clone());
            }
            wire.insert(
                "pack".to_string(),
                body.get("pack")
                    .cloned()
                    .filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                    .unwrap_or_else(|| json!("default")),
            );
            if let Some(sticker) = body.get("sticker") {
                wire.insert("sticker".to_string(), sticker.clone());
            }
        }
        _ => return None,
    }
    if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        wire.insert("idempotency_key".to_string(), json!(key));
    }
    Some(Value::Object(wire))
}

// ===== 本地持久化 / 会话状态键名 =====

/// 会话flags kv 键。
pub fn conv_flags_key(conv_id: &str) -> String {
    format!("conv_flags:{conv_id}")
}

/// 已读标记 kv 键。
pub fn unread_mark_key(conv_id: &str) -> String {
    format!("chat:unread_mark:{conv_id}")
}

/// 本地删除 kv 键。
pub fn local_delete_key(conv_id: &str) -> String {
    format!("chat:local_delete:{conv_id}")
}

/// 消息保留窗口 kv 键；空会话回退通配键。
pub fn retention_key(conv_id: &str) -> String {
    if conv_id.trim().is_empty() {
        "chat:retention:*".to_string()
    } else {
        format!("chat:retention:{conv_id}")
    }
}

/// 阅后即焚条目键（conv + msg）。
pub fn burn_key(conv_id: &str, msg_id: &str) -> String {
    format!("{conv_id}\u{1}{msg_id}")
}

/// 极简 query 编码（不引新依赖）：unreserved 原样，空格 → `%20`，其余百分号编码。
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 本地删除恢复窗口：7 天（与 wxlike-message::DELETE_RECOVER_WINDOW_MS 同值）。
pub const CHAT_DELETE_RECOVER_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// 秘密消息阅后即焚默认 TTL：60 秒。
pub const CHAT_SECRET_DEFAULT_TTL_MS: u64 = 60_000;
/// 秘密消息合法 TTL 上界：7 天。
pub const CHAT_SECRET_MAX_TTL_MS: u64 = 7 * 24 * 3600 * 1000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_ms_formats_utc() {
        assert_eq!(iso_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_ms(1_000), "1970-01-01T00:00:01.000Z");
        assert_eq!(iso_ms(1_792_886_400_000), "2026-10-25T00:00:00.000Z");
        assert_eq!(iso_ms(86_399_000), "1970-01-01T23:59:59.000Z");
        assert_eq!(iso_ms(1_709_208_000_000), "2024-02-29T12:00:00.000Z");
    }

    #[test]
    fn peer_of_finds_the_other_side() {
        assert_eq!(peer_of("d-u1~u2", "u1").as_deref(), Some("u2"));
        assert_eq!(peer_of("g-abc", "u1"), None);
        assert_eq!(recipients_of("d-u1~u2", "u1"), vec!["u2".to_string()]);
        assert!(recipients_of("g-abc", "u1").is_empty());
    }

    #[test]
    fn effective_key_prefers_request_key() {
        // 空白请求键回退到 conv+client_msg_id 派生键；两者都空才返回 None。
        assert_eq!(
            messaging_effective_key("d-a~b", "cid", Some("  ")),
            Some("messaging.send:d-a~b:cid".to_string())
        );
        assert_eq!(
            messaging_effective_key("d-a~b", "cid", Some("  my-key ")),
            Some("my-key".to_string())
        );
        assert_eq!(
            messaging_effective_key("d-a~b", " cid ", None),
            Some("messaging.send:d-a~b:cid".to_string())
        );
        assert_eq!(messaging_effective_key("d-a~b", "  ", None), None);
    }

    #[test]
    fn rich_wire_body_unknown_kind_is_none() {
        assert_eq!(
            messaging_send_rich_wire_body("location", &json!({}), None),
            None
        );
        let voice = messaging_send_rich_wire_body(
            "voice",
            &json!({ "media_id": "v1", "duration_ms": 3000, "junk": 1 }),
            Some("  "),
        );
        let wire = voice.expect("voice body");
        assert_eq!(wire["kind"], json!("voice"));
        assert_eq!(wire["media_id"], json!("v1"));
        assert!(!wire.as_object().unwrap().contains_key("idempotency_key"));
    }

    #[test]
    fn url_encode_handles_space_and_unreserved() {
        assert_eq!(url_encode("a b-1_2"), "a%20b-1_2");
        assert_eq!(url_encode("x~y.z"), "x~y.z");
    }
}
