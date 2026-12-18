//! `GET /api/conversations`（P0 会话归档列表面）。
//!
//! 归档过滤在**服务端**生效（不是前端过滤）：
//! * 默认（无参）：`ConversationFilter::default()` —— 排除已归档、隐藏会话；
//! * `?archived=1`：只看已归档（`archived_only`）；
//! * `?include_archived=1`：全量（`all`，含归档与隐藏）。
//!
//! 权限：只列调用者所在会话。范围来自 [`super::allowed_convs`]（群 + 直聊，
//! 逐个过 `authorize_conv`），以 `ConversationScope::Only` 下推给信箱查询；
//! 空范围直接返回空页，避免 `Only(&[])` 在 SQL 层退化成无范围（越权）。
//!
//! 游标：`ConversationCursor` 无 serde 派生，这里用本地 JSON DTO + URL-safe
//! base64 编码成不透明 `cursor` 查询参数。

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use wxlike_message::{ConversationCursor, ConversationFilter, ConversationScope};

use super::{allowed_convs, HistoryAuth, HistoryDeps};

#[derive(Deserialize)]
pub(crate) struct ConversationsQuery {
    /// `1`/`true`/`yes` = 只看归档。
    archived: Option<String>,
    /// `1`/`true`/`yes` = 包含归档（全量）。优先级高于 `archived`。
    include_archived: Option<String>,
    limit: Option<usize>,
    /// 上一页返回的不透明游标。
    cursor: Option<String>,
}

/// 游标线上格式（base64 解码后的 JSON）。字段名短以压缩查询串。
#[derive(Serialize, Deserialize)]
struct ListCursor {
    p: bool,
    t: u64,
    c: String,
}

fn truthy(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("1") | Some("true") | Some("yes"))
}

fn encode_cursor(c: &ConversationCursor) -> String {
    let raw = serde_json::to_vec(&ListCursor {
        p: c.pinned,
        t: c.last_at_ms,
        c: c.conv_id.clone(),
    })
    .unwrap_or_default();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
}

fn decode_cursor(s: &str) -> Option<ConversationCursor> {
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim())
        .ok()?;
    let lc: ListCursor = serde_json::from_slice(&raw).ok()?;
    Some(ConversationCursor {
        pinned: lc.p,
        last_at_ms: lc.t,
        conv_id: lc.c,
    })
}

pub(crate) async fn list(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Query(q): Query<ConversationsQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let filter = if truthy(&q.include_archived) {
        ConversationFilter::all()
    } else if truthy(&q.archived) {
        ConversationFilter::archived_only()
    } else {
        ConversationFilter::default()
    };
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let after = q.cursor.as_deref().and_then(decode_cursor);

    // 权限范围：只列调用者所在会话。
    let allowed = allowed_convs(&deps.platform, &deps.store, &authed.user_id);
    if allowed.is_empty() {
        return Ok(Json(serde_json::json!({
            "conversations": [],
            "next_cursor": null,
            "has_more": false,
        })));
    }

    // W1b 边界：`conversations` 列表（ConversationPage/keyset 游标）尚未进入
    // `MessageStorePort`（PG `PgMessageStore` 暂无该方法），仍走具体 SQLite 信箱；
    // 待 W1c 平台投影/会话列表端口化后再切到 `deps.message_port`。
    let page = deps
        .mailbox
        .conversations(
            &authed.user_id,
            ConversationScope::Only(&allowed),
            filter,
            after.as_ref(),
            limit,
        )
        .map_err(|e| {
            tracing::error!(error = %e, "conversations list failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
        })?;

    let conversations: Vec<serde_json::Value> = page
        .items
        .iter()
        .map(|r| {
            serde_json::json!({
                "conv_id": r.conv_id,
                "owner_type": r.owner_type,
                "last_seq": r.last_seq,
                "last_at_ms": r.last_at_ms,
                "last_sender": r.last_sender,
                "last_type": r.last_type,
                "preview": r.preview,
                "pinned": r.pinned,
                "muted": r.muted,
                "archived": r.archived,
                "unread": r.unread,
                "member_count": r.member_count,
            })
        })
        .collect();

    let next_cursor = page.next.as_ref().map(encode_cursor);
    Ok(Json(serde_json::json!({
        "conversations": conversations,
        "next_cursor": next_cursor,
        "has_more": page.next.is_some(),
    })))
}
