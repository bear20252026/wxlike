//! 文本消息分支：`kind=text`（服务端默认值，不显式发 kind）。

use serde_json::{json, Map, Value};

/// 校验非空文本并写入 `text` 字段。
pub(super) fn build(body: &mut Map<String, Value>, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err(
            "msg.send: kind=text 必须提供非空 text（服务端对空文本回 422 text required）"
                .to_string(),
        );
    }
    body.insert("text".to_string(), json!(text));
    // text 是服务端默认值：不显式发 kind，保持老调用方的线体逐字不变。
    Ok(())
}
