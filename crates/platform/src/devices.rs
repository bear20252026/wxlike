//! **handler 层**（`devices`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use crate::auth::Authed;
use crate::db::offload;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::PlatformState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};

use crate::domain::devices::{DeviceReg, DeviceView};

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/devices", post(register))
        .route("/api/devices", get(list))
        // 远程下线：撤销该设备的会话 token（后续请求 401/403）。
        // 与 sessions.rs 的 `POST /api/devices/{device_id}/revoke`（step-up 变体）
        // 路径深度/方法不同，可共存；本端点是登录用户自助下线自己设备的直接入口。
        .route("/api/devices/{device_id}", delete(remove))
}

async fn register(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(reg): ApiJson<DeviceReg>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    offload(&platform, move |p| p.register_device(&me, &reg)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 列出本人设备（脱敏：不含推送 token 明文）。
async fn list(
    State(platform): State<PlatformState>,
    authed: Authed,
) -> std::result::Result<Json<Vec<DeviceView>>, ApiError> {
    let me = authed.user_id.clone();
    let token = authed.token.clone();
    let views = offload(&platform, move |p| p.device_views(&me, &token)).await?;
    Ok(Json(views))
}

/// 下线本人一台设备。命中 0 行（不存在或属于他人）统一 404，不泄露存在性。
async fn remove(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(device_id): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    let id = device_id.clone();
    let n = offload(&platform, move |p| p.revoke_device(&me, &id)).await?;
    if n == 0 {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "device not found"));
    }
    Ok(StatusCode::NO_CONTENT)
}
