//! 平台 admin 会话 refresh：一次性条件消费、同 sid 续链与本地桥接同步。

use axum::extract::State;
use axum::Json;
use serde::Deserialize;

use crate::accounts::BindPlatformSessionInput;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use wxlike_platform::extract::{ApiJson, PeerAddr};
use wxlike_platform::SessionPair;

use super::super::Shared;
use super::login::client_ip;

#[derive(Deserialize)]
pub(crate) struct RefreshBody {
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
pub(in crate::http) async fn refresh(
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
