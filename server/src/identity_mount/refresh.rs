//! 刷新令牌旋转：`POST /api/auth/refresh`（公开）。
//!
//! 旧 refresh 经 `identity_refresh.used_at` 条件更新一次性失效（并发只有一个
//! 赢家，重放吊销整条链）；无效/过期/已消费/已撤销/重放/非 user audience 统一
//! 401 `REFRESH_INVALID`。行为与拆分前完全一致。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use wxlike_platform::AccountSessions;

use crate::mount_common::{err_response, parse_json};

use super::support::{platform_call, require_str, IdentityState};

/// `POST /api/auth/refresh`（公开）：refresh_token 旋转签发新 access+refresh。
pub(super) async fn auth_refresh(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(refresh_token) = require_str(&payload, "refresh_token") else {
        return err_response(StatusCode::UNAUTHORIZED, "REFRESH_INVALID");
    };
    let refresh_token = refresh_token.to_string();
    let pair = match platform_call(&s.platform, move |p| {
        p.rotate_session_refresh(&refresh_token)
    })
    .await
    {
        Ok(pair) => pair,
        Err(wxlike_platform::PlatformError::Unauthorized) => {
            return err_response(StatusCode::UNAUTHORIZED, "REFRESH_INVALID");
        }
        Err(err) => {
            tracing::warn!(%err, "auth refresh 旋转失败");
            return err_response(StatusCode::INTERNAL_SERVER_ERROR, "REFRESH_FAILED");
        }
    };
    if pair.access_token == pair.refresh_token {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "REFRESH_FAILED");
    }
    (
        StatusCode::OK,
        Json(json!({
            "access_token": pair.access_token,
            "refresh_token": pair.refresh_token,
            "expires_at": pair.expires_at,
            "audience": pair.audience,
            "user_id": pair.user_id,
            "sid": pair.sid,
        })),
    )
        .into_response()
}
