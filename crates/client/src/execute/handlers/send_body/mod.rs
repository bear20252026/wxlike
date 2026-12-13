//! `msg.send` 请求体构造：按消息类型拆成 text/image/voice 子模块，
//! 引用回复（quote/reply_to）由 [`quote`] 统一追加。
//!
//! 纯函数、不碰网络；字段与服务端 `SendBody` 对齐，单测在 `handlers.rs` 内逐字段断言。

use serde_json::{json, Value};

use super::str_param;

mod image;
mod quote;
mod text;
mod voice;

/// 构造 `msg.send` 的 JSON body。`kind` 缺省为 `text`；未知类型本地先拒。
pub(super) fn build_send_body(params: &Value) -> Result<Value, String> {
    let key = str_param(params, "idempotency_key")?;
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("text");
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let media_id = params
        .get("media_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut body = serde_json::Map::new();
    body.insert("idempotency_key".to_string(), json!(key));

    match kind {
        "text" => text::build(&mut body, text)?,
        "image" => image::build(&mut body, text, media_id)?,
        "voice" => voice::build(&mut body, params, media_id)?,
        other => {
            return Err(format!(
                "UNSUPPORTED_MESSAGE_KIND: 客户端当前仅支持 text/image/voice，收到 kind={other:?}；\
                 file/video/location/card 需服务端 SendBody 扩展对应枚举与落库后再开放 \
                 （见 artifacts/agent-reports/media-msg-report.md BLOCKED）"
            ));
        }
    }

    quote::append(&mut body, params);
    Ok(Value::Object(body))
}
