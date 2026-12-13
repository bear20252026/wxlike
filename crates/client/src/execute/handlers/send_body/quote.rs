//! 引用回复：显式 `quote_of` 优先；命令面 `reply_to` 是 #331 的旧名，翻译一次。

use serde_json::{json, Map, Value};

/// 把归一化后的引用 id 写入 `quote_of`；两者皆空则不发该键。
pub(super) fn append(body: &mut Map<String, Value>, params: &Value) {
    let quote = params
        .get("quote_of")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            params
                .get("reply_to")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    if let Some(q) = quote {
        body.insert("quote_of".to_string(), json!(q));
    }
}
