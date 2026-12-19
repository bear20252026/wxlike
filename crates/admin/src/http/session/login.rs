//! 登录面：adminx 本地账号校验 + 平台 admin 会话对签发桥接。

use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::accounts::{BindPlatformSessionInput, Session};
use crate::config::Config;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use wxlike_platform::extract::{ApiJson, PeerAddr};
use wxlike_platform::SessionDevice;

use super::super::Shared;

#[derive(Deserialize)]
pub(crate) struct LoginBody {
    username: String,
    password: String,
    #[serde(default)]
    totp: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct LoginReply {
    /// 兼容旧前端：平台签发时等于 `access_token`；本地回退时为本地会话令牌。
    token: String,
    session: Session,
    /// 是否为平台签发的 admin 会话对（`true`）；本地回退为 `false`。
    platform: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    access_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audience: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sid: Option<String>,
}

impl LoginReply {
    fn local(token: String, session: Session) -> Self {
        Self {
            token,
            session,
            platform: false,
            access_token: None,
            refresh_token: None,
            expires_at: None,
            audience: None,
            sid: None,
        }
    }

    fn platform(
        access_token: String,
        refresh_token: String,
        expires_at: i64,
        audience: String,
        sid: String,
        session: Session,
    ) -> Self {
        Self {
            token: access_token.clone(),
            session,
            platform: true,
            access_token: Some(access_token),
            refresh_token: Some(refresh_token),
            expires_at: Some(expires_at),
            audience: Some(audience),
            sid: Some(sid),
        }
    }
}

/// 可信代理模式下从 `X-Forwarded-For` 取真实客户端地址。
///
/// XFF 链形如 `client, proxy1, proxy2`：**最左段由客户端可控、可任意伪造**，
/// 反向代理每经过一跳会把它看到的 TCP 对端追加到**最右**。adminx 的布尔
/// `trust_proxy` 模式假定紧邻的 TCP 对端就是受信反向代理，因此锚定**最右**
/// 非空段——它是受信代理追加的、代理实际看到的客户端；最左伪造段一律不采信
/// （#654 HIGH 7：旧实现取 `split(',').next()`，攻击者可在最左塞任意 IP 绕过
/// 按 IP 的登录退避/审计归因）。
///
/// 多跳代理链（代理之间还存在不可信跳）需要显式可信 CIDR 白名单做"从右向左
/// 剥离"，当前布尔模式不建模该列表，故不按 IP 剥离，只锚定最右受信跳。
pub(super) fn trusted_client_from_xff(header: &str) -> Option<&str> {
    header
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .last()
}

/// M-06：登录来源只从可信渠道取。
///
/// * `trust_proxy` 打开时取 `X-Forwarded-For` 最右段（受信代理追加的真实客户端）；
/// * 否则用 TCP 对端；取不到就留空（退避仍按账号生效，只是没有 IP 维度）。
///
/// body 里的任何自称地址都不参与。
pub(super) fn client_ip(
    cfg: &Config,
    headers: &axum::http::HeaderMap,
    peer: Option<std::net::SocketAddr>,
) -> String {
    if cfg.trust_proxy {
        if let Some(xff) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
        {
            if let Some(client) = trusted_client_from_xff(xff) {
                return client.to_string();
            }
        }
    }
    peer.map(|p| p.ip().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::trusted_client_from_xff;

    #[test]
    fn xff_leftmost_forgery_is_ignored_and_rightmost_used() {
        // 最左是攻击者伪造的 9.9.9.9，最右才是受信代理追加的真实客户端。
        assert_eq!(
            trusted_client_from_xff("9.9.9.9, 1.2.3.4"),
            Some("1.2.3.4")
        );
        assert_eq!(
            trusted_client_from_xff("  9.9.9.9 , 1.2.3.4  "),
            Some("1.2.3.4")
        );
        // 单段（代理直接覆盖 XFF）也能取到。
        assert_eq!(trusted_client_from_xff("1.2.3.4"), Some("1.2.3.4"));
        // 空值/纯空白：None，调用方回退 TCP 对端，绝不返回伪造串。
        assert_eq!(trusted_client_from_xff(""), None);
        assert_eq!(trusted_client_from_xff("  ,  "), None);
    }
}

// `PeerAddr` 提取器复用 platform 的公共实现（`wxlike_platform::extract::PeerAddr`），
// 与 platform 注册/登录共用同一份 `FromRequestParts` 行为，避免两处复制漂移。

pub(in crate::http) async fn login(
    State(app): State<Shared>,
    headers: axum::http::HeaderMap,
    peer: PeerAddr,
    ApiJson(body): ApiJson<LoginBody>,
) -> Result<Json<LoginReply>> {
    // M-06：来源地址只从"可信的地方"取——直连时是 TCP 对端，反代后是
    // 我们显式信任的 X-Forwarded-For。以前读 body 里的 `ip`，等于让客户端
    // 自报家门，退避和留痕都能被伪造。
    let ip = client_ip(&app.cfg, &headers, peer.0);
    let user_agent = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    // 登录里有 argon2 校验 + 会话表写入 + 可能的平台签发：整段进阻塞池（ADR-28）。
    let reply = offload(move || login_blocking(app, body, ip, user_agent)).await?;
    Ok(Json(reply))
}

/// 阻塞池内执行的登录主流程：先过 adminx 本地账号体系，再按需签发平台会话对。
fn login_blocking(
    app: Shared,
    body: LoginBody,
    ip: String,
    user_agent: Option<String>,
) -> Result<LoginReply> {
    // 1) 先走 adminx 本地账号体系：口令、TOTP、退避、停用、角色都在这一层判定。
    let (local_session, legacy_token) = app.accounts.login(
        &body.username,
        &body.password,
        body.totp.as_deref(),
        app.cfg.session_ttl_ms,
        &ip,
    )?;
    tracing::info!(
        actor = %local_session.actor,
        role = local_session.role.as_str(),
        mfa = local_session.mfa,
        "后台登录"
    );
    issue_platform_login_reply(&app, local_session, &legacy_token, &ip, user_agent)
}

/// 平台句柄可用时签发 admin audience 会话对并桥接本地会话；未装配则回退本地会话。
fn issue_platform_login_reply(
    app: &Shared,
    local_session: Session,
    legacy_token: &str,
    ip: &str,
    user_agent: Option<String>,
) -> Result<LoginReply> {
    // 2) 未装配平台会话句柄（只读测试装配 / 平台库打开失败）：回退本地会话，
    //    响应显式 platform:false，绝不伪装成平台会话对。
    let Some(issuer) = app.session_issuer().cloned() else {
        return Ok(LoginReply::local(legacy_token.to_string(), local_session));
    };

    // 3) 已挂平台句柄但缺归属用户：明确 503，不伪造签发。
    let Some(platform_user_id) = app.cfg.platform_admin_user_id.clone() else {
        return Err(AdminError::PlatformUserMissing);
    };

    // 4) 经平台公开门面签发 admin audience 会话对（平台写 sessions.audience='admin'
    //    与 identity_refresh.audience='admin'）。
    let device = SessionDevice {
        device_id: None,
        device_name: user_agent,
        ip: Some(ip.to_string()),
    };
    let pair = issuer.issue_admin_pair(&platform_user_id, app.cfg.session_ttl_ms, Some(&device))?;

    // 5) 用平台 access token 桥接一条本地会话行，门内既有 accounts.session()
    //    即可识别 Bearer；删掉第 1 步的临时本地令牌行，避免两枚有效会话。
    let _ = app.accounts.logout(legacy_token);
    app.accounts
        .bind_platform_session(&BindPlatformSessionInput {
            account_id: &local_session.account_id,
            mfa: local_session.mfa,
            expires_at: pair.expires_at,
            ip,
            access_token: &pair.access_token,
            sid: &pair.sid,
            platform_user_id: &pair.user_id,
            refresh_token: &pair.refresh_token,
        })?;
    let bridged = app
        .accounts
        .session(&pair.access_token)?
        .unwrap_or(local_session);
    Ok(LoginReply::platform(
        pair.access_token,
        pair.refresh_token,
        pair.expires_at,
        pair.audience,
        pair.sid,
        bridged,
    ))
}
