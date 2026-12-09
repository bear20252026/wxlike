//! G09 实时通信 HTTP 动作面：通话邀请/接听/拒绝/取消/结束/状态、设备选择、
//! 通话密钥轮换、通话录制、录制同意/停止、直播观看。
//!
//! 媒体平面（LiveKit sidecar / SFU / str0m 冷备 / 录制管线 / TURN 凭据）在本构建
//! 未装配：路由**真实挂载**、先做平台会话鉴权与参数校验，再诚实返回 501 稳定码，
//! **不伪造接通、不伪造录制/直播状态**。TURN 凭据端点在 `routes/dev.rs` 单独处理
//! （缺 `WXLIKE_TURN_SECRET` → 501 `TURN_NOT_CONFIGURED`）。
//!
//! 注：`/api/live/{id}/leave` 与 `/api/live/{id}/stop` 已由平台 `Platform::router`
//! 挂载（`crates/platform/src/live.rs`），此处不重复注册以免 axum 同方法同模式冲突；
//! 本文件只补缺失的 `watch`。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_of, err_response, parse_json};

#[derive(Clone)]
struct CallsState {
    platform: PlatformState,
}

/// 装配 G09 通话/录制/直播路由。
pub fn assemble(platform: &PlatformState) -> Router {
    let state = CallsState {
        platform: platform.clone(),
    };
    Router::new()
        // 通话控制面。
        .route("/api/calls", post(call_invite))
        .route("/api/calls/{id}", get(call_state))
        .route("/api/calls/{id}/accept", post(call_control))
        .route("/api/calls/{id}/reject", post(call_control))
        .route("/api/calls/{id}/cancel", post(call_control))
        .route("/api/calls/{id}/end", post(call_control))
        .route("/api/calls/{id}/hangup", post(call_control))
        .route("/api/calls/{id}/keys/rotate", post(call_keys_rotate))
        .route("/api/calls/{id}/recording", post(call_recording))
        // 设备选择（客户端媒体面，服务端无媒体平面）。
        .route("/api/devices/select", post(device_select))
        // 录制同意/停止。
        .route("/api/recordings/{id}/consent", post(recording_consent))
        .route("/api/recordings/{id}/stop", post(recording_stop))
        // 直播观看（leave/stop 已在平台路由）。
        .route("/api/live/{id}/watch", post(live_watch))
        .with_state(state)
}

/// POST 类动作的统一前置：鉴权 + JSON 校验，然后返回 501。
fn deny_post(
    platform: &PlatformState,
    headers: &HeaderMap,
    body: &Bytes,
    code: &str,
    message: &str,
) -> Response {
    if actor_of(platform, headers).is_none() {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    }
    if parse_json(body).is_none() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({ "error": code, "message": message })),
    )
        .into_response()
}

/// GET 类动作的统一前置：鉴权，然后返回 501。
fn deny_get(platform: &PlatformState, headers: &HeaderMap, code: &str, message: &str) -> Response {
    if actor_of(platform, headers).is_none() {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    }
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({ "error": code, "message": message })),
    )
        .into_response()
}

fn non_empty_id(id: &str) -> bool {
    !id.is_empty()
}

async fn call_invite(State(s): State<CallsState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(actor) = actor_of(&s.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let has_peer = ["callee", "peer", "conversation_id", "conv_id"]
        .iter()
        .any(|k| {
            payload
                .get(*k)
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.is_empty())
        });
    if !has_peer {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let _ = actor;
    deny_post(
        &s.platform,
        &headers,
        &body,
        "CALL_MEDIA_PLANE_NOT_CONFIGURED",
        "通话媒体平面（LiveKit/SFU/信令通道）未装配；未发起任何呼叫，不伪造接通",
    )
}

async fn call_state(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_get(
        &s.platform,
        &headers,
        "CALL_PLANE_NOT_CONFIGURED",
        "服务端通话状态存储/媒体平面未装配；无权威通话状态可返回",
    )
}

async fn call_control(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_post(
        &s.platform,
        &headers,
        &body,
        "CALL_MEDIA_PLANE_NOT_CONFIGURED",
        "通话控制面依赖未装配的媒体/信令平面；未执行接听/拒绝/取消/结束",
    )
}

async fn call_keys_rotate(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_post(
        &s.platform,
        &headers,
        &body,
        "CALL_KEY_CHANNEL_NOT_CONFIGURED",
        "通话 E2EE 密钥轮换通道（媒体平面/密钥分发）未装配；未轮换任何密钥",
    )
}

async fn call_recording(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_post(
        &s.platform,
        &headers,
        &body,
        "RECORDING_PLANE_NOT_CONFIGURED",
        "通话录制管线未装配；未开始/停止任何录制",
    )
}

async fn device_select(State(s): State<CallsState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(actor) = actor_of(&s.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let has_device = ["device_id", "kind", "media_id"].iter().any(|k| {
        payload
            .get(*k)
            .and_then(|v| v.as_str())
            .is_some_and(|v| !v.is_empty())
    });
    if !has_device {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let _ = actor;
    deny_post(
        &s.platform,
        &headers,
        &body,
        "DEVICE_SELECTION_UNAVAILABLE",
        "服务端无媒体设备平面；设备选择由客户端媒体栈执行，服务端不伪造选择结果",
    )
}

async fn recording_consent(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_post(
        &s.platform,
        &headers,
        &body,
        "RECORDING_PLANE_NOT_CONFIGURED",
        "录制同意/录制管线未装配；未记录任何同意状态",
    )
}

async fn recording_stop(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_post(
        &s.platform,
        &headers,
        &body,
        "RECORDING_PLANE_NOT_CONFIGURED",
        "录制停止依赖未装配的录制管线；未停止任何录制",
    )
}

async fn live_watch(
    State(s): State<CallsState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !non_empty_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    deny_post(
        &s.platform,
        &headers,
        &body,
        "LIVE_PLANE_NOT_CONFIGURED",
        "直播媒体平面（SFU/LiveKit/观看会话）未装配；未建立任何观看会话",
    )
}
