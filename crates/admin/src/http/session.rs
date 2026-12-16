//! 会话面：登录、登出、当前会话与 TOTP 绑定/确认/停用，以及第 4 轮的
//! 平台 admin 会话 refresh / revoke。

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::accounts::{BindPlatformSessionInput, Session};
use crate::auth::AdminAuth;
use crate::config::Config;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::rbac::Role;
use wxlike_platform::extract::{ApiJson, PeerAddr};
use wxlike_platform::{SessionDevice, SessionPair};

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

// `PeerAddr` 提取器复用 platform 的公共实现（`wxlike_platform::extract::PeerAddr`），
// 与 platform 注册/登录共用同一份 `FromRequestParts` 行为，避免两处复制漂移。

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

pub(super) async fn logout(State(app): State<Shared>, incoming: AdminAuth) -> Result<StatusCode> {
    offload(move || {
        // 先验会话，再删：否则任何人拿任意串都能触发一次 DELETE
        let _ = incoming.writer()?;
        app.accounts.logout(incoming.credential())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct RefreshBody {
    refresh_token: String,
}

/// refresh 重放命中后，best-effort 同步删除 adminx 本地桥接会话、吊销平台 sid 链并记台账。
///
/// 平台已在事务内吊销整条 sid 链；这里的本地同步仅为让同 sid 旧 access 在门内立即失效，
/// 任何一步失败都不改变 401 结论（调用方以 `let _ =` 丢弃结果）。
fn sync_replayed_sid_blocking(app: Shared, sid: String) -> Result<()> {
    if let Some(target) = app.accounts.session_by_sid(&sid)? {
        app.accounts.delete_sessions_by_sid(&sid)?;
        if let Some(uid) = target.platform_user_id.as_deref() {
            if let Some(iss) = app.session_issuer() {
                let _ = iss.revoke_sid_chain(uid, &sid);
            }
        }
    }
    app.accounts
        .record_revoked_sid(&sid, "system:refresh-replay")?;
    Ok(())
}

/// 旋转成功后把新 access/refresh 桥接到同一本地会话（同 sid），门内即可识别新 Bearer。
fn bridge_rotated_session_blocking(app: Shared, pair: SessionPair, ip: String) -> Result<()> {
    if let Some(existing) = app.accounts.session_by_sid(&pair.sid)? {
        app.accounts.delete_sessions_by_sid(&pair.sid)?;
        app.accounts
            .bind_platform_session(&BindPlatformSessionInput {
                account_id: &existing.account_id,
                mfa: existing.mfa,
                expires_at: pair.expires_at,
                ip: &ip,
                access_token: &pair.access_token,
                sid: &pair.sid,
                platform_user_id: &pair.user_id,
                refresh_token: &pair.refresh_token,
            })?;
    } else {
        tracing::warn!(
            sid = %pair.sid,
            "refresh 旋转成功但无本地桥接会话，仅返回平台会话对"
        );
    }
    Ok(())
}

/// 构造 refresh 成功响应（`token` 与 `access_token` 同值，兼容旧前端）。
fn refresh_reply(pair: &SessionPair) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "access_token": pair.access_token,
        "refresh_token": pair.refresh_token,
        "expires_at": pair.expires_at,
        "audience": pair.audience,
        "sid": pair.sid,
        "token": pair.access_token,
    }))
}

/// `POST /api/admin/auth/refresh`（公开：body 带 refresh_token，无 access bearer）。
///
/// 真实调用平台 `rotate_session_refresh_scoped(token, "admin")`：一次性条件消费、
/// 新 access/refresh 保持 admin audience 与同一 sid。错误映射：
/// * 空 / 未知 / 过期 / 已撤销 → 401 `REFRESH_INVALID`；
/// * user 链 refresh 打 adminx → 401 `AUDIENCE_MISMATCH`（只读预读，不消费）；
/// * 重放（平台 `RefreshReplayed{sid}`）→ 401 `REFRESH_REPLAYED`，并同步吊销本地桥接/台账；
/// * 平台不可用（未装配句柄 / 平台库故障）→ 503 `ADMIN_REFRESH_UNAVAILABLE`。
pub(super) async fn refresh(
    State(app): State<Shared>,
    headers: axum::http::HeaderMap,
    peer: PeerAddr,
    ApiJson(body): ApiJson<RefreshBody>,
) -> Result<Json<serde_json::Value>> {
    let refresh_token = body.refresh_token.trim().to_string();
    if refresh_token.is_empty() {
        return Err(AdminError::RefreshInvalid);
    }
    let Some(issuer) = app.session_issuer().cloned() else {
        return Err(AdminError::RefreshUnavailable(
            "adminx 未装配平台会话句柄，无法旋转 refresh".into(),
        ));
    };
    let ip = client_ip(&app.cfg, &headers, peer.0);

    // 只读预读：平台 scoped 方法把"audience 不符"与"无效/过期"都归为 Unauthorized，
    // 这里先按链上真实 audience 区分，且不消费该 refresh。
    let chain_issuer = issuer.clone();
    let chain_token = refresh_token.clone();
    let info = offload(move || chain_issuer.refresh_chain(&chain_token)).await?;
    let Some(info) = info else {
        return Err(AdminError::RefreshInvalid);
    };
    if info.audience != "admin" {
        return Err(AdminError::AudienceMismatch(format!(
            "refresh 链 audience={}，adminx 只接受 admin 链",
            info.audience
        )));
    }

    // 真实旋转（平台侧一次性条件更新 + 同 sid 续链，重放由平台事务吊销整链）。
    let rotate_issuer = issuer.clone();
    let rotate_token = refresh_token.clone();
    let rotated = offload(move || rotate_issuer.rotate(&rotate_token)).await;
    let pair = match rotated {
        Ok(pair) => pair,
        Err(AdminError::RefreshReplayed(sid)) => {
            // 平台已在事务内吊销整条 sid 链；同步删除 adminx 本地桥接行并记台账，
            // 保证同 sid 的旧 access 在门内也立即失效（best-effort，不改变 401 结论）。
            let sync_app = app.clone();
            let sync_sid = sid.clone();
            let _ = offload(move || sync_replayed_sid_blocking(sync_app, sync_sid)).await;
            tracing::warn!(sid = %sid, "admin refresh 重放，已同步吊销本地桥接与台账");
            return Err(AdminError::RefreshReplayed(sid));
        }
        Err(other) => return Err(other),
    };

    // 旋转成功：把新 access/refresh 桥接到同一本地会话（同 sid），门内即可识别新 Bearer。
    let bridge_app = app.clone();
    let bridge_pair = pair.clone();
    let bridge_ip = ip.clone();
    offload(move || bridge_rotated_session_blocking(bridge_app, bridge_pair, bridge_ip)).await?;

    Ok(refresh_reply(&pair))
}

#[derive(Deserialize, Default)]
pub(super) struct RevokeBody {
    #[serde(default)]
    sid: Option<String>,
}

/// `POST /api/admin/auth/revoke`（门后）。`{sid}` 吊销指定会话；空 body 吊销当前会话。
/// 重复吊销幂等 200 `{revoked:true}`；从未存在的 sid → 404；吊销他人且非 superadmin → 403。
pub(super) async fn revoke(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<RevokeBody>,
) -> Result<Json<serde_json::Value>> {
    let caller = incoming.writer()?.clone();
    let credential = incoming.credential().to_string();
    let target_sid = body
        .sid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let reply = offload(move || -> Result<serde_json::Value> {
        // 无显式 sid：吊销当前会话（本地令牌 + 其平台 sid 链）。
        let Some(sid) = target_sid else {
            app.accounts.logout(&credential)?;
            if let Some(s) = caller.sid.as_deref() {
                if let Some(issuer) = app.session_issuer() {
                    if let Some(uid) = caller.platform_user_id.as_deref() {
                        // 平台侧 refresh 链 + access 行在同一事务内吊销；失败不阻断本地登出。
                        let _ = issuer.revoke_sid_chain(uid, s);
                    }
                }
                app.accounts.delete_sessions_by_sid(s)?;
                app.accounts.record_revoked_sid(s, &caller.actor)?;
            }
            return Ok(serde_json::json!({"revoked": true, "scope": "current"}));
        };

        // 显式 sid：幂等台账优先（重复吊销回 200，而不是 404）。
        if app.accounts.was_revoked_sid(&sid)? {
            return Ok(serde_json::json!({"revoked": true, "idempotent": true, "sid": sid}));
        }
        let Some(target) = app.accounts.session_by_sid(&sid)? else {
            return Err(AdminError::NotFound);
        };
        if caller.role != Role::Superadmin && target.account_id != caller.account_id {
            return Err(AdminError::RevokeForbidden(format!(
                "只能吊销自己的会话；目标 sid={sid} 属于 {}",
                target.actor
            )));
        }

        // 本地桥接行 + 平台 access/refresh 链一并吊销（平台侧失败不阻断本地吊销）。
        app.accounts.delete_sessions_by_sid(&sid)?;
        if let Some(issuer) = app.session_issuer() {
            if let Some(uid) = target.platform_user_id.as_deref() {
                let _ = issuer.revoke_sid_chain(uid, &sid);
            }
        }
        app.accounts.record_revoked_sid(&sid, &caller.actor)?;
        Ok(serde_json::json!({"revoked": true, "sid": sid}))
    })
    .await?;
    Ok(Json(reply))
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
