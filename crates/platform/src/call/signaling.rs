//! handler 层（`call_signaling`）：1v1 通话信令 HTTP 路由。
//!
//! 只做提取器、鉴权、错误映射，不写 SQL、不实现状态机（都在
//! [`crate::domain::call_signaling`]）。
//!
//! 路由（均需会话鉴权，actor 只来自令牌）：
//! - `POST /api/call/invite`            主叫发起 `{callee_id, kind?, conv_id?}`
//! - `POST /api/call/{id}/accept`       被叫接听
//! - `POST /api/call/{id}/decline`      被叫拒绝
//! - `POST /api/call/{id}/hangup`       任一方挂断（振铃期按角色记取消/拒绝）
//! - `GET  /api/call/ice`               诚实的 ICE/TURN 配置探测
//! - `GET  /api/call/session/{id}`      1v1 会话详情（独立路径，不与多人房间 `/api/call/{conv}` 复用分派）

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::Authed;
use crate::db::offload;
use crate::domain::call_signaling::{CallSessionView, ILLEGAL_TRANSITION_MARKER};
use crate::error::{ApiError, PlatformError};
use crate::{Platform, PlatformState};

pub(super) fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/call/invite", post(invite))
        .route("/api/call/session/{id}", get(get_session))
        .route("/api/call/{id}/accept", post(accept))
        .route("/api/call/{id}/decline", post(decline))
        .route("/api/call/{id}/hangup", post(hangup))
        .route("/api/call/ice", get(ice))
}

#[derive(Debug, Deserialize)]
pub struct InviteBody {
    pub callee_id: String,
    #[serde(default)]
    pub conv_id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

async fn invite(
    State(platform): State<PlatformState>,
    authed: Authed,
    Json(body): Json<InviteBody>,
) -> Result<Json<CallSessionView>, ApiError> {
    let me = authed.user_id.clone();
    let callee = body.callee_id;
    let conv_id = body.conv_id;
    let kind = body.kind.unwrap_or_else(|| "audio".to_string());
    let view = offload(&platform, move |p| {
        p.call_invite(&me, &callee, conv_id.as_deref(), &kind)
    })
    .await?;
    Ok(Json(view))
}

async fn get_session(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let me = authed.user_id.clone();
    let session = offload(&platform, move |p| p.call_session_get(&me, &id)).await?;
    Ok(Json(json!({
        "id": session.id,
        "conv_id": session.conv_id,
        "caller_id": session.caller_id,
        "callee_id": session.callee_id,
        "kind": session.kind,
        "state": session.state,
        "created_at": session.created_at,
        "ended_at": session.ended_at,
    })))
}

async fn accept(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<CallSessionView>, ApiError> {
    run_action(&platform, &authed.user_id, &id, Platform::call_accept).await
}

async fn decline(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<CallSessionView>, ApiError> {
    run_action(&platform, &authed.user_id, &id, Platform::call_decline).await
}

async fn hangup(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<CallSessionView>, ApiError> {
    run_action(&platform, &authed.user_id, &id, Platform::call_hangup).await
}

/// 统一跑一个会话动作并把域错误映射成 HTTP：
/// - 非法状态转移（哨兵）→ **400** `ILLEGAL_CALL_TRANSITION`（任务契约）；
/// - 第三方/不存在 → 域层已给 `NotFound` → 404；
/// - 其余走 `PlatformError → ApiError` 的既有映射。
async fn run_action<F>(
    platform: &PlatformState,
    me: &str,
    id: &str,
    f: F,
) -> Result<Json<CallSessionView>, ApiError>
where
    F: FnOnce(&Platform, &str, &str) -> crate::error::Result<CallSessionView> + Send + 'static,
{
    let me = me.to_string();
    let id = id.to_string();
    let result = offload(platform, move |p| f(p, &me, &id)).await;
    match result {
        Ok(view) => Ok(Json(view)),
        Err(PlatformError::Blocked(marker)) if marker == ILLEGAL_TRANSITION_MARKER => Err(
            ApiError::new(StatusCode::BAD_REQUEST, "ILLEGAL_CALL_TRANSITION"),
        ),
        Err(e) => Err(e.into()),
    }
}

/// ICE/TURN 配置探测。
///
/// **诚实原则**：未配置真实 `WXLIKE_TURN_URL` + `WXLIKE_TURN_SECRET` 时，
/// 精确返回 `{"enabled":false,"reason":"turn_not_configured"}`，绝不编造
/// `turn:` 地址或凭据。配置齐全时只回真实环境变量里的 URI 与凭据签发端点，
/// 短期凭据仍由 `GET /api/turn/credentials`（需登录）签发。
async fn ice(State(_platform): State<PlatformState>, _authed: Authed) -> Json<Value> {
    let url = std::env::var("WXLIKE_TURN_URL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let secret = std::env::var("WXLIKE_TURN_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty());
    match (url, secret) {
        (Some(url), Some(_)) => Json(json!({
            "enabled": true,
            "uris": [url],
            "credential_endpoint": "/api/turn/credentials",
        })),
        _ => Json(json!({
            "enabled": false,
            "reason": "turn_not_configured",
        })),
    }
}
