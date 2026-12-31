//! `/api/captcha`、`/api/recovery/code`、`/api/recovery/reset`：人机挑战、
//! 一次性恢复码签发与密码重置。
//!
//! 语义与原 platform handler 等价：
//! * `POST /api/captcha` 公开，返回 `{challenge_id,question,expires_in_ms}`；
//! * `POST /api/recovery/code` 需会话；账号已开 2FA 时返回 412，否则签发恢复码；
//! * `POST /api/recovery/reset` 公开，先过登录风控（可带 captcha），成功清风控、
//!   失败记一次失败计数（issue #19 的计数方向保持不变）。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::json;
use wxlike_platform::{
    AccountRecovery, AccountSecurity, ApiError, ResetBody, CAPTCHA_TTL_MS, RECOVERY_TTL_MS,
};
use wxlike_risk::Action;

use crate::mount_common::actor_or_response;

use super::super::support::IdentityState;

pub(super) fn routes() -> Router<IdentityState> {
    Router::new()
        .route("/api/captcha", post(issue_captcha))
        .route("/api/recovery/code", post(issue_recovery))
        .route("/api/recovery/reset", post(reset))
}

/// 公开人机挑战：`{challenge_id, question, expires_in_ms}`。
async fn issue_captcha(State(s): State<IdentityState>) -> Result<Response, ApiError> {
    let (challenge_id, question) = s.platform.issue_captcha().await.map_err(ApiError::from)?;
    Ok(Json(json!({
        "challenge_id": challenge_id,
        "question": question,
        "expires_in_ms": CAPTCHA_TTL_MS,
    }))
    .into_response())
}

/// 会话鉴权：签发一次性恢复码；2FA 已启用时必须先带验证码（412）。
async fn issue_recovery(
    State(s): State<IdentityState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    if s.platform
        .totp_enabled(&me)
        .await
        .map_err(ApiError::from)?
    {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "totp code required to issue a recovery code",
        ));
    }
    let code: String = s
        .platform
        .issue_recovery_code(&me)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(json!({
        "recovery_code": code,
        "expires_in_ms": RECOVERY_TTL_MS,
    }))
    .into_response())
}

/// 公开密码重置：风控闸门 + 一次性恢复码校验；成功清计数、失败记计数。
async fn reset(State(s): State<IdentityState>, body: Bytes) -> Result<Response, ApiError> {
    let reg: ResetBody = serde_json::from_slice(&body)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid recovery reset body"))?;
    let key = format!("recovery:{}", reg.name);
    s.platform
        .risk_gate(Action::Login, &key, reg.captcha())
        .await
        .map_err(ApiError::from)?;
    // 失败要计数、成功要清空（issue #19）：`?` 让失败直接返回而不记录是旧 bug，
    // 这里显式 match，保证无效恢复码可被限流、重置成功才清账。
    let status = match s
        .platform
        .reset_password_with_code(&reg.name, &reg.recovery_code, &reg.new_password)
        .await
    {
        Ok(_) => {
            s.platform
                .risk_clear(Action::Login, &key)
                .await
                .map_err(ApiError::from)?;
            StatusCode::NO_CONTENT
        }
        Err(err) => {
            s.platform
                .risk_record(Action::Login, &key)
                .await
                .map_err(ApiError::from)?;
            return Err(ApiError::from(err));
        }
    };
    Ok(status.into_response())
}
