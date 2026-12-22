//! 当前会话查询与 TOTP 绑定 / 确认 / 停用。

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;

use crate::auth::AdminAuth;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::super::Shared;

pub(in crate::http) async fn me(
    State(app): State<super::super::AdminSessionState>,
    incoming: AdminAuth,
    // #683：与 #680 统一鉴权脊柱共用 `AdminSession` 提取器（只认 Audience::Admin），
    // 再叠加 adminx 本地的 MFA/写权限闸门；两者缺一不可。
    _admin_session: wxlike_api::AdminSession,
) -> Result<Json<serde_json::Value>> {
    let (session, account, sla) = offload(move || {
        let session = incoming.writer()?.clone();
        let account = app
            .accounts
            .account(&session.actor)?
            .ok_or(AdminError::NotFound)?;
        Ok((session, account, app.cfg.report_sla_ms))
    })
    .await?;
    Ok(Json(serde_json::json!({
        "session": session,
        "account": account,
        "report_sla_ms": sla,
    })))
}

#[derive(Deserialize)]
pub(crate) struct CodeBody {
    code: String,
}

/// 覆盖既有 MFA 时必须带凭据：`password`（登录密码）和/或 `old_code`（当前 TOTP）。
/// 首次绑定（账号尚无 secret）可省略。
#[derive(Deserialize)]
pub(crate) struct EnrollBody {
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    old_code: Option<String>,
}

pub(in crate::http) async fn totp_enroll(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<EnrollBody>,
) -> Result<Json<serde_json::Value>> {
    let (actor, secret) = offload(move || {
        let session = incoming.writer()?;
        // 不可无凭据覆盖既有 MFA：服务端按"是否已绑定"决定是否校验密码/旧码。
        let secret = app.accounts.totp_enroll_verified(
            &session.actor,
            body.password.as_deref(),
            body.old_code.as_deref(),
        )?;
        Ok((session.actor.clone(), secret))
    })
    .await?;
    // 密钥只在这一次响应里出现；之后任何接口都只说"已配置"。
    Ok(Json(serde_json::json!({
        "secret": secret,
        "otpauth": format!("otpauth://totp/wxlike-admin:{}?secret={}&issuer=wxlike-admin", actor, secret),
        "next": "POST /api/me/totp/confirm {code} 激活；激活后重新登录才会拿到可写的会话",
    })))
}

/// `incoming` 必须排在 `ApiJson` **前面**：axum 按参数顺序跑提取器，
/// 于是未认证的请求只会拿到 401/403，不会拿到"缺 `code` 字段"这句
/// 请求体契约（#245 的原始形状就是这样漏的）。
pub(in crate::http) async fn totp_confirm(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<Json<serde_json::Value>> {
    offload(move || {
        let session = incoming.writer()?;
        app.accounts.totp_confirm(&session.actor, &body.code)
    })
    .await?;
    Ok(Json(serde_json::json!({
        "mfa_enabled": true,
        "next": "重新登录（带动态码）才会得到 mfa=true 的会话，那才能写",
    })))
}

pub(in crate::http) async fn totp_disable(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<StatusCode> {
    offload(move || {
        let session = incoming.writer()?;
        app.accounts.totp_disable(&session.actor, &body.code)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
