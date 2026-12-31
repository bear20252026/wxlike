//! G05 搜索域挂载：`POST /api/v1/search/actions/{action}`。
//!
//! * `search.query` / `search.content`：走 `wxlike_search::SearchService`（注册的
//!   Provider 各自做可见性授权；当前组合根未注册内容 Provider，故返回空页而非越权结果）。
//! * `search.trends`：`TrendsSource` 未接真实热度源时由 `UnavailableTrends` 产出
//!   `available:false` + 稳定原因，**不返回空数组冒充榜单**。
//!
//! 鉴权：平台会话 actor；搜索以 viewer 身份进入域内授权，读接口不返回无权内容。

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use wxlike_content::Content;
use wxlike_platform::PlatformState;
use wxlike_search::{
    trends_or_unavailable, SearchError, SearchService, TrendsOutcome, UnavailableTrends,
};

use crate::mount_common::{actor_or_response, err_response, parse_json};

#[derive(Clone)]
struct SearchState {
    service: Arc<SearchService>,
    platform: PlatformState,
}

/// 装配搜索域路由。注册 wxlike-content 真实内容 Provider（moment/article/video/status
/// 四 scope，可见性授权在 Provider 内逐条走内容读时裁决）；热搜仍无真实源，走
/// [`UnavailableTrends`]。`content` 与 content/favorites 共用同一个 `Arc<Content>`。
pub fn assemble(platform: &PlatformState, content: Arc<Content>) -> Router {
    let mut service = SearchService::new(Vec::new());
    service.register_content(content);
    let service = Arc::new(service);
    let state = SearchState {
        service,
        platform: platform.clone(),
    };
    Router::new()
        .route("/api/v1/search/actions/{action}", post(search_action))
        .with_state(state)
}

async fn search_action(
    State(state): State<SearchState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

    match action.as_str() {
        "search.trends" => trends(&payload),
        "search.capabilities" => capabilities(&state.service),
        "search.query" | "search.content" => query(&state.service, &actor, &payload).await,
        other => err_response(
            StatusCode::BAD_REQUEST,
            &format!("UNKNOWN_SEARCH_ACTION:{other}"),
        ),
    }
}

/// 内容四 scope 的注册状态。`capabilities` 与 `query` 成功响应共用同一份，
/// 避免两处字面量各自演进时漏报某个 scope。
fn content_scopes_json(service: &SearchService) -> Value {
    json!({
        "moment": service.has_scope("moment"),
        "article": service.has_scope("article"),
        "video": service.has_scope("video"),
        "status": service.has_scope("status"),
    })
}

/// 搜索域自省：内容四 scope 注册情况与已注册 Provider 列表（不泄露内容，仅元数据）。
fn capabilities(service: &Arc<SearchService>) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "content_available": service.content_available(),
            "scopes": content_scopes_json(service),
            "registered": service.scopes(),
        })),
    )
        .into_response()
}

/// 热搜：无真实源 → `available:false`（`UnavailableTrends.available()==false`）。
fn trends(payload: &Value) -> Response {
    let limit = payload
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(10)
        .clamp(1, 50) as usize;
    let since_ms = payload
        .get("since_ms")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| wxlike_core::types::now_ms() as i64);

    let source: &dyn wxlike_search::TrendsSource = &UnavailableTrends;
    let outcome = trends_or_unavailable(Some(source), since_ms, limit);
    let body = match outcome {
        TrendsOutcome::Ready { window_ms, .. } => json!({
            "available": true,
            "window_ms": window_ms,
            "terms": []
        }),
        TrendsOutcome::Unavailable { reason } => json!({
            "available": false,
            "terms": [],
            "reason": reason
        }),
    };
    (StatusCode::OK, Json(body)).into_response()
}

/// 综合/内容搜索：以 viewer 进入 `SearchService`，域内 Provider 负责可见性过滤。
async fn query(service: &Arc<SearchService>, actor: &str, payload: &Value) -> Response {
    let Some(q) = payload
        .get("q")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let scopes: Vec<String> = payload
        .get("scopes")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // 转成 owned：cursor 要进 `spawn_blocking` 的 `'static` 闭包，不能借用 payload。
    let cursor = payload
        .get("cursor")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let limit = payload
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;

    let search_service = Arc::clone(service);
    let q = q.to_string();
    let actor = actor.to_string();
    let ran = tokio::task::spawn_blocking(move || {
        search_service.search(&actor, &q, &scopes, cursor.as_deref(), limit)
    })
    .await;

    match ran {
        Ok(Ok(page)) => {
            let items: Vec<Value> = page
                .items
                .iter()
                .map(|it| {
                    json!({
                        "doc_id": it.doc_id,
                        "kind": it.kind,
                        "title": it.title,
                        "snippet": it.snippet,
                        "created_at": it.created_at
                    })
                })
                .collect();
            (
                StatusCode::OK,
                Json(json!({
                    "items": items,
                    "next_cursor": page.next_cursor,
                    "has_more": page.has_more,
                    "content_available": service.content_available(),
                    "scopes": content_scopes_json(service),
                })),
            )
                .into_response()
        }
        Ok(Err(SearchError::Query(_))) | Ok(Err(SearchError::UnknownScope(_))) => {
            err_response(StatusCode::BAD_REQUEST, "BAD_INPUT")
        }
        Ok(Err(SearchError::Internal(_))) => {
            err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
        }
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn content_scopes_json_lists_all_four_scopes() {
        let service = SearchService::new(Vec::new());
        let scopes = content_scopes_json(&service);
        // 空服务下四个 scope 都必须存在且为 false：
        // 缺键（Null）、类型被改、或任一 scope 被错误置 true 都会红。
        for key in ["moment", "article", "video", "status"] {
            assert_eq!(
                scopes[key].as_bool(),
                Some(false),
                "空服务下 scope {key} 应为 false，实际：{scopes}"
            );
        }
    }
}
