//! `/api/devices`：注册推送设备、列出本人脱敏设备、下线一台设备。
//!
//! 行为与迁移前 platform `/api/devices` HTTP handler 等价：
//! 注册成功 204；列表返回脱敏 `DeviceView`（不含推送 token 明文）；删除命中 0 行
//! 统一 404 `device not found`，不泄露设备是否存在。actor 只来自平台会话。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use wxlike_platform::{AccountDevices, ApiError, Authed, DeviceReg, DeviceView};

use crate::mount_common::actor_or_response;

use super::super::support::{platform_call_api, IdentityState};

pub(super) fn routes() -> Router<IdentityState> {
    Router::new()
        .route("/api/devices", post(register))
        .route("/api/devices", get(list))
        // 远程下线：撤销该设备的会话 token（后续请求 401/403）。
        // 与 sessions 的 `POST /api/devices/{device_id}/revoke`（step-up 变体）
        // 路径深度/方法不同，可共存；本端点是登录用户自助下线自己设备的直接入口。
        .route("/api/devices/{device_id}", delete(remove))
}

async fn register(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    let reg: DeviceReg = serde_json::from_slice(&body)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid device registration body"))?;
    platform_call_api(&s.platform, move |p| {
        p.register_device(&me, &reg).map_err(ApiError::from)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// 列出本人设备（脱敏：不含推送 token 明文）。
async fn list(State(s): State<IdentityState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    // `device_views` 用当前会话 token 标记 `current`；缺凭据时 actor 已在上面拒绝，
    // 这里仅作防御性空串兜底。
    let token = Authed::bearer_from(&headers)
        .unwrap_or_default()
        .to_string();
    let views: Vec<DeviceView> = platform_call_api(&s.platform, move |p| {
        p.device_views(&me, &token).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(views).into_response())
}

/// 下线本人一台设备。命中 0 行（不存在或属于他人）统一 404，不泄露存在性。
async fn remove(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    let id = device_id;
    let n = platform_call_api(&s.platform, move |p| {
        p.revoke_device(&me, &id).map_err(ApiError::from)
    })
    .await?;
    if n == 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "device not found"));
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}
