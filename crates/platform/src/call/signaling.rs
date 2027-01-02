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
use crate::domain::call_signaling::{CallSessionView, ILLEGAL_TRANSITION_MARKER};
use crate::error::{ApiError, PlatformError};
use crate::PlatformState;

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
    let view = async {
        let p = &platform;
        p.call_invite(&me, &callee, conv_id.as_deref(), &kind).await
    }
    .await?;
    emit_call_signal(&platform, &authed.user_id, &view).await;
    Ok(Json(view))
}

async fn get_session(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let me = authed.user_id.clone();
    let session = async {
        let p = &platform;
        p.call_session_get(&me, &id).await
    }
    .await?;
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
    let view = run_action(&platform, &authed.user_id, &id, CallAction::Accept).await?;
    emit_call_signal(&platform, &authed.user_id, &view).await;
    Ok(Json(view))
}

async fn decline(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<CallSessionView>, ApiError> {
    let view = run_action(&platform, &authed.user_id, &id, CallAction::Decline).await?;
    emit_call_signal(&platform, &authed.user_id, &view).await;
    Ok(Json(view))
}

async fn hangup(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<CallSessionView>, ApiError> {
    let view = run_action(&platform, &authed.user_id, &id, CallAction::Hangup).await?;
    emit_call_signal(&platform, &authed.user_id, &view).await;
    Ok(Json(view))
}

/// 把一次 1v1 通话状态变更经现有实时连接（MqHub 瞬态 `call.signal` 帧）
/// 直投给对端，替代客户端轮询 `/api/call/session/{id}`。
///
/// 只投在线端：离线用户由推送通道负责；发布失败只记日志，不回滚已提交状态。
async fn emit_call_signal(platform: &PlatformState, actor: &str, view: &CallSessionView) {
    let peer = if view.caller_id == actor {
        &view.callee_id
    } else {
        &view.caller_id
    };
    let env = wxlike_core::Envelope {
        version: wxlike_core::PROTOCOL_VERSION,
        conv_id: view.conv_id.clone(),
        sender: actor.to_string(),
        to: vec![peer.clone()],
        seq: 0,
        kind: wxlike_core::types::MsgKind::System,
        body: wxlike_core::types::MsgBody::Custom {
            kind: wxlike_core::custom_kind::CALL_SIGNAL.to_string(),
            payload: serde_json::to_value(view).unwrap_or_else(|_| json!({})),
        },
        sent_at_ms: wxlike_core::types::now_ms(),
        msg_id: wxlike_core::Envelope::new_msg_id(),
        quote_of: None,
        receipt: None,
    };
    platform.emit(env).await;
}

/// 统一跑一个会话动作并把域错误映射成 HTTP：
/// - 非法状态转移（哨兵）→ **400** `ILLEGAL_CALL_TRANSITION`（任务契约）；
/// - 第三方/不存在 → 域层已给 `NotFound` → 404；
/// - 其余走 `PlatformError → ApiError` 的既有映射。
enum CallAction {
    Accept,
    Decline,
    Hangup,
}

async fn run_action(
    platform: &PlatformState,
    me: &str,
    id: &str,
    action: CallAction,
) -> Result<CallSessionView, ApiError> {
    let result = match action {
        CallAction::Accept => platform.call_accept(me, id).await,
        CallAction::Decline => platform.call_decline(me, id).await,
        CallAction::Hangup => platform.call_hangup(me, id).await,
    };
    match result {
        Ok(view) => Ok(view),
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
