//! 图片消息分支：`kind=image`，必须带非空 `media_id`，说明文字可选。

use serde_json::{json, Map, Value};

/// 写入 `kind`/`media_id`，可选写入 `text`。缺 `media_id` 直接拒绝，绝不静默降级成空文本。
pub(super) fn build(
    body: &mut Map<String, Value>,
    text: &str,
    media_id: Option<&str>,
) -> Result<(), String> {
    let mid = media_id.ok_or_else(|| {
        "MEDIA_ID_REQUIRED: kind=image 的消息必须携带非空 media_id（先完成 \
         media.upload.complete 取得 media_id），不得静默退化为文本"
            .to_string()
    })?;
    body.insert("kind".to_string(), json!("image"));
    body.insert("media_id".to_string(), json!(mid));
    // 图片说明文字可选；服务端 image 分支当前不持久化它，但 SendBody.text
    // 是合法字段，带上不报错。空串则不发该键（serde default 等价）。
    if !text.is_empty() {
        body.insert("text".to_string(), json!(text));
    }
    Ok(())
}
