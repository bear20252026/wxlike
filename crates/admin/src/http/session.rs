//! 会话面：登录、登出、当前会话与 TOTP 绑定/确认/停用。

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::accounts::Session;
use crate::auth::AdminAuth;
use crate::config::Config;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::Shared;

#[derive(Deserialize)]
pub(super) struct LoginBody {
    username: String,
    password: String,
    #[serde(default)]
    totp: Option<String>,
}

#[derive(Serialize)]
pub(super) struct LoginReply {
    token: String,
    session: Session,
}

/// M-06：登录来源只从可信渠道取。
///
/// * `trust_proxy` 打开时取 `X-Forwarded-For` 的第一个地址（反代追加在左边）；
/// * 否则用 TCP 对端；取不到就留空（退避仍按账号生效，只是没有 IP 维度）。
///
/// body 里的任何自称地址都不参与。
fn client_ip(
    cfg: &Config,
    headers: &axum::http::HeaderMap,
    peer: Option<std::net::SocketAddr>,
) -> String {
    if cfg.trust_proxy {
        if let Some(first) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return first.to_string();
        }
    }
    peer.map(|p| p.ip().to_string()).unwrap_or_default()
}

/// 取 TCP 对端地址的宽松提取器：`axum::serve` 带 `ConnectInfo` 时拿得到，
/// `tower::oneshot` 这类没有连接信息的调用则安静地给 `None`。
pub(super) struct PeerAddr(Option<std::net::SocketAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for PeerAddr {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map(|c| c.0),
        ))
    }
}

pub(super) async fn login(
    State(app): State<Shared>,
    headers: axum::http::HeaderMap,
    peer: PeerAddr,
    ApiJson(body): ApiJson<LoginBody>,
) -> Result<Json<LoginReply>> {
    // M-06：来源地址只从"可信的地方"取——直连时是 TCP 对端，反代后是
    // 我们显式信任的 X-Forwarded-For。以前读 body 里的 `ip`，等于让客户端
    // 自报家门，退避和留痕都能被伪造。
    let ip = client_ip(&app.cfg, &headers, peer.0);
    // 登录里有 argon2 校验 + 会话表写入：整段进阻塞池（ADR-28）。
    let (session, token) = offload(move || {
        app.accounts.login(
            &body.username,
            &body.password,
            body.totp.as_deref(),
            app.cfg.session_ttl_ms,
            &ip,
        )
    })
    .await?;
    tracing::info!(actor = %session.actor, role = session.role.as_str(), mfa = session.mfa, "后台登录");
    Ok(Json(LoginReply { token, session }))
}

pub(super) async fn logout(State(app): State<Shared>, incoming: AdminAuth) -> Result<StatusCode> {
    offload(move || {
        // 先验会话，再删：否则任何人拿任意串都能触发一次 DELETE
        let _ = incoming.writer()?;
        app.accounts.logout(incoming.credential())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn me(
    State(app): State<Shared>,
    incoming: AdminAuth,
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
pub(super) struct CodeBody {
    code: String,
}

pub(super) async fn totp_enroll(
    State(app): State<Shared>,
    incoming: AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let (actor, secret) = offload(move || {
        let session = incoming.writer()?;
        let secret = app.accounts.totp_enroll(&session.actor)?;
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
pub(super) async fn totp_confirm(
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

pub(super) async fn totp_disable(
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
