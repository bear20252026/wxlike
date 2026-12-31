//! 会话内搜索（P0）：`GET /api/conv/{conv_id}/search?q=&before_seq=&limit=`。
//!
//! 与全局 `GET /api/search/messages` 的边界：
//! * 本端点**只搜调用者所在的那一个会话**，成员校验在入口（[`authorize_conv`]），
//!   非成员 403，绝不做跨会话/全库搜索（越权）；
//! * 服务端 keyset 分页：`before_seq` 是排他上界，游标是"本次已扫描到的最旧
//!   消息 seq"，客户端翻页不会漏消息也不会重复；
//! * 命中结果带 `seq` / `msg_id`(hex) / `sender` / `snippet` / `sent_at_ms`。
//!
//! 实现说明：归档正文是 bincode blob，无法用 SQL `LIKE` 可靠匹配（见
//! `Store::search_messages` 的同款说明），因此在服务端按 seq 倒序分页扫描
//! `page_messages` 并在 Rust 侧做大小写不敏感子串匹配；扫描页数有上限，
//! 避免超长会话无界遍历。这是 P0 诚实实现，后续可换 Tantivy 会话内索引。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use wxlike_platform::GovernanceGate;

use super::model::{message_json, secret_ttl_expired};
use super::{authorize_conv_async, secret_ttl_or_fail_closed, HistoryAuth, HistoryDeps};

/// 查询串长度上限（字符数）。超长明确 400，不做静默截断——截断会让客户端
/// 以为搜的是完整词，且不同语言下字符/字节长度不一致。
const MAX_Q_CHARS: usize = 256;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 50;
/// 每次从归档取的页数（`page_messages` 单页上限 200，这里取 100）。
const PAGE_SIZE: i64 = 100;
/// 单次请求最多扫描的归档页数（100 条/页 × 20 = 2000 条），到顶后用
/// `next_before_seq` 让客户端继续翻，而不是在一个请求里无界扫描。
const MAX_SCAN_PAGES: usize = 20;
const SNIPPET_CHARS: usize = 120;

#[derive(Deserialize)]
pub(crate) struct ConvSearchQuery {
    q: Option<String>,
    /// 排他游标：只返回 seq < before_seq 的消息；缺省/0 = 从最新开始。
    before_seq: Option<i64>,
    limit: Option<usize>,
}

#[derive(serde::Serialize)]
struct ConvSearchItem {
    seq: i64,
    msg_id: String,
    sender: String,
    snippet: String,
    /// 与 `Envelope.sent_at_ms`（u64，epoch 毫秒）及 `history/model.rs` 的
    /// wire 类型保持一致；直接透传，不做 i64 截断、也不用 0 兜底。
    sent_at_ms: u64,
}

/// 取正文前 `SNIPPET_CHARS` 个字符作为摘要片段；超长加省略号。
fn clip_snippet(text: &str) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(SNIPPET_CHARS).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

/// 校验并归一化搜索查询：非空、长度上限、limit 收敛到 `1..=50`、游标非负。
/// 返回 `(原始 needle, 本次上限, 起始排他游标)`。
fn validate_search_query(
    q: &ConvSearchQuery,
) -> Result<(String, usize, i64), (StatusCode, String)> {
    let needle = q.q.as_deref().unwrap_or_default().trim().to_string();
    if needle.is_empty() {
        // 空 q 明确 400（区别于全局搜索的 422，本端点契约要求 400）。
        return Err((StatusCode::BAD_REQUEST, "q is required".into()));
    }
    if needle.chars().count() > MAX_Q_CHARS {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("q too long (max {MAX_Q_CHARS} chars)"),
        ));
    }
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let before = q.before_seq.unwrap_or(0).max(0);
    Ok((needle, limit, before))
}

/// 按 seq 倒序分页扫描归档，做大小写不敏感子串匹配；返回命中项与下一页游标。
///
/// 游标是"本次实际扫描到的最旧消息 seq"（排他），中途达到 limit 也保留，
/// 保证客户端翻页不重不漏；扫描页数到顶时同样保留游标以便续翻。
async fn scan_conv_messages(
    deps: &HistoryDeps,
    conv_id: &str,
    needle_lc: &str,
    ttl_ms: u64,
    limit: usize,
    mut before: i64,
) -> Result<(Vec<ConvSearchItem>, Option<i64>), (StatusCode, String)> {
    let mut items: Vec<ConvSearchItem> = Vec::new();
    let mut cursor: Option<i64> = None;
    let mut pages = 0usize;

    loop {
        let (rows, next_before) = deps
            .archive
            .page_messages(conv_id, before, PAGE_SIZE as usize)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "conv search page failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
            })?;
        if rows.is_empty() {
            cursor = None;
            break;
        }
        pages += 1;

        // `page_messages` 返回升序；从新到旧扫描，保证命中结果按 seq 降序。
        for row in rows.iter().rev() {
            // 每处理一条就推进游标，即使它被跳过（撤回/消失/不匹配），
            // 这样中途达到 limit 时游标仍是"已扫描到的最旧 seq"，翻页不重不漏。
            cursor = Some(row.seq);
            if row.withdrawn {
                continue;
            }
            if secret_ttl_expired(ttl_ms, &message_json(row)) {
                continue;
            }
            let preview = row.envelope.body.preview_text();
            if preview.to_lowercase().contains(needle_lc) {
                items.push(ConvSearchItem {
                    seq: row.seq,
                    msg_id: hex::encode(row.envelope.msg_id),
                    sender: row.envelope.sender.clone(),
                    snippet: clip_snippet(&preview),
                    sent_at_ms: row.envelope.sent_at_ms,
                });
                if items.len() >= limit {
                    break;
                }
            }
        }

        if items.len() >= limit {
            break;
        }
        match next_before {
            Some(older) => {
                if pages >= MAX_SCAN_PAGES {
                    // 扫描预算用尽：保留 cursor，客户端可继续翻页。
                    break;
                }
                before = older;
            }
            None => {
                cursor = None;
                break;
            }
        }
    }
    Ok((items, cursor))
}

pub(crate) async fn search(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    Query(q): Query<ConvSearchQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // 成员校验：与 /api/history 同口径，非成员 403，不泄露会话是否存在。
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }

    let (needle, limit, before) = validate_search_query(&q)?;
    let needle_lc = needle.to_lowercase();
    // #679：存储故障必须 fail-closed 上抛 500，不能像旧表达式
    // `.map(|s| s.ttl_ms).unwrap_or(0)` 那样把故障伪装成 ttl=0 而放行到期消息。
    let ttl_ms = secret_ttl_or_fail_closed(deps.platform.secret_state(&conv_id).await)?;

    let (items, cursor) =
        scan_conv_messages(&deps, &conv_id, &needle_lc, ttl_ms, limit, before).await?;
    let has_more = cursor.is_some();
    Ok(Json(serde_json::json!({
        "conv_id": conv_id,
        "query": needle,
        "items": items,
        "next_before_seq": cursor,
        "has_more": has_more,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_platform::SecretState;

    /// #679 负向回归（conv_search，会话内搜索）：模拟存储层 `secret_state`
    /// 返回 `Err`，必须 fail-closed 上抛 500，绝不能像旧实现
    /// `secret_state(...).map(|s| s.ttl_ms).unwrap_or(0)` 那样折叠成 ttl=0
    /// 而把已到期的阅后即焚消息放进会话内搜索结果。
    #[tokio::test]
    async fn conv_search_secret_ttl_storage_fault_fails_closed() {
        let fault: Result<SecretState, &str> = Err("simulated sqlite failure");
        // 修复前的旧表达式：同一存储故障被伪装成 ttl=0（fail-open）。
        let legacy_ttl = fault.clone().map(|s| s.ttl_ms).unwrap_or(0);
        assert_eq!(legacy_ttl, 0, "旧实现把 conv_search 存储故障伪装成 ttl=0");
        // 修复后：同一故障经共享 helper 上抛 500，绝不返回 0。
        let err = secret_ttl_or_fail_closed(fault).unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(err.1, "internal error");
    }
}
