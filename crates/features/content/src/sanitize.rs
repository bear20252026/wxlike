//! 公众号文章受限富文本净化（content-v1 G05-02）。
//!
//! 只接受受限文档结构：`{blocks:[{type, text, href}]}`，`type ∈ p/h/link`。
//! * span 文本不允许任何 HTML 标签字面量（`<`/`>` 直接拒绝，不做"过滤后保留"）；
//! * link 的 href 仅允许 `http://`/`https://`，`javascript:`/`data:` 等一律拒绝；
//! * 服务端渲染 `body_html` 时对文本做 HTML 转义，链接用安全属性（rel=noopener）。
//!
//! 不引入 ammonia/tiptap 依赖：首版结构极小，白名单比黑名单更可靠；后续若要支持
//! 更多块类型，再在本模块内扩展并补测试，不把任意 HTML 放进存储。

use serde_json::{json, Value};

use crate::error::{ContentError, Result};

const ALLOWED_TYPES: &[&str] = &["p", "h", "link"];

/// 校验并净化文章 doc，返回 `(clean_doc, body_html)`。
pub fn sanitize_article_doc(doc: &Value) -> Result<(Value, String)> {
    let blocks = doc
        .get("blocks")
        .and_then(Value::as_array)
        .ok_or_else(|| ContentError::BadInput("doc.blocks 必须是数组".into()))?;
    if blocks.is_empty() {
        return Err(ContentError::BadInput("文章正文不能为空".into()));
    }
    let mut clean = Vec::with_capacity(blocks.len());
    let mut html = String::new();
    for (i, block) in blocks.iter().enumerate() {
        let ty = block
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| ContentError::BadInput(format!("blocks[{i}].type 缺失")))?;
        if !ALLOWED_TYPES.contains(&ty) {
            return Err(ContentError::BadInput(format!("不支持的块类型: {ty}")));
        }
        let text = block.get("text").and_then(Value::as_str).unwrap_or("");
        if text.chars().count() > 20_000 {
            return Err(ContentError::BadInput("单块文本过长（≤20000 字符）".into()));
        }
        // span 文本纯净化：拒绝 HTML 标签字面量（契约：<b> 等直接拒绝）。
        if text.contains('<') || text.contains('>') {
            return Err(ContentError::BadInput(
                "正文文本不允许 HTML 标签字面量".into(),
            ));
        }
        let mut clean_block = json!({ "type": ty, "text": text });
        match ty {
            "link" => {
                let href = block
                    .get("href")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ContentError::BadInput("link 块缺少 href".into()))?;
                if !is_safe_url(href) {
                    return Err(ContentError::BadInput(format!(
                        "链接仅允许 http/https：{href}"
                    )));
                }
                clean_block["href"] = json!(href);
                html.push_str(&format!(
                    "<p><a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a></p>",
                    escape_attr(href),
                    escape_html(text)
                ));
            }
            "h" => {
                html.push_str(&format!("<h2>{}</h2>", escape_html(text)));
            }
            _ => {
                html.push_str(&format!("<p>{}</p>", escape_html(text)));
            }
        }
        clean.push(clean_block);
    }
    Ok((json!({ "blocks": clean }), html))
}

/// 仅允许 http/https（拒绝 javascript:/data:/vbscript: 与协议相对 URL）。
fn is_safe_url(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("http://") || u.starts_with("https://")
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_attr(s: &str) -> String {
    escape_html(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_html_literal_and_dangerous_scheme() {
        let doc = json!({"blocks":[{"type":"p","text":"<b>x</b>"}]});
        assert!(sanitize_article_doc(&doc).is_err());
        let js = json!({"blocks":[{"type":"link","text":"x","href":"javascript:alert(1)"}]});
        assert!(sanitize_article_doc(&js).is_err());
        let data = json!({"blocks":[{"type":"link","text":"x","href":"data:text/html,x"}]});
        assert!(sanitize_article_doc(&data).is_err());
    }

    #[test]
    fn accepts_safe_doc_and_escapes() {
        let doc = json!({"blocks":[
            {"type":"h","text":"标题"},
            {"type":"p","text":"正文 & 更多"},
            {"type":"link","text":"示例","href":"https://example.com/a?b=1"}
        ]});
        let (clean, html) = sanitize_article_doc(&doc).unwrap();
        assert!(html.contains("&amp;"));
        assert!(html.contains("https://example.com/a?b=1"));
        assert!(clean["blocks"][2]["href"]
            .as_str()
            .unwrap()
            .starts_with("https://"));
    }
}
