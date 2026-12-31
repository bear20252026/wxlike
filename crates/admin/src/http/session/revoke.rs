//! 会话吊销与登出：当前会话 / 指定 sid 两条路径，幂等台账与平台 sid 链同步。

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;

use crate::accounts::Session;
use crate::auth::AdminAuth;
use crate::auth::Role;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::super::Shared;

pub(in crate::http) async fn logout(
    State(app): State<Shared>,
    incoming: AdminAuth,
) -> Result<StatusCode> {
    offload(move || {
        // 先验会话，再删：否则任何人拿任意串都能触发一次 DELETE
        let _ = incoming.writer()?;
        app.accounts.logout(incoming.credential())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
pub(crate) struct RevokeBody {
    #[serde(default)]
    sid: Option<String>,
}

/// 归一化显式目标 sid：去空白、丢弃空串；`None` 表示吊销当前会话。
fn parse_target_sid(raw: Option<String>) -> Option<String> {
    raw.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `POST /api/admin/auth/revoke`（门后）。`{sid}` 吊销指定会话；空 body 吊销当前会话。
/// 重复吊销幂等 200 `{revoked:true}`；从未存在的 sid → 404；吊销他人且非 superadmin → 403。
pub(in crate::http) async fn revoke(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<RevokeBody>,
) -> Result<Json<serde_json::Value>> {
    let caller = incoming.writer()?.clone();
    let credential = incoming.credential().to_string();
    let target_sid = parse_target_sid(body.sid);

    let reply = revoke_blocking(app, caller, credential, target_sid).await?;
    Ok(Json(reply))
}

/// 阻塞池内执行吊销：按是否显式给出 sid 分流到当前会话 / 指定会话两条路径。
async fn revoke_blocking(
    app: Shared,
    caller: Session,
    credential: String,
    target_sid: Option<String>,
) -> Result<serde_json::Value> {
    match target_sid {
        None => revoke_current_session(&app, &caller, &credential).await,
        Some(sid) => revoke_explicit_session(&app, &caller, &sid).await,
    }
}

/// 无显式 sid：吊销当前会话（本地令牌 + 其平台 sid 链）。
async fn revoke_current_session(
    app: &Shared,
    caller: &Session,
    credential: &str,
) -> Result<serde_json::Value> {
    app.accounts.logout(credential)?;
    if let Some(s) = caller.sid.as_deref() {
        if let Some(issuer) = app.session_issuer() {
            if let Some(uid) = caller.platform_user_id.as_deref() {
                // 平台侧 refresh 链 + access 行在同一事务内吊销；失败不阻断本地登出。
                let _ = issuer.revoke_sid_chain(uid, s).await;
            }
        }
        app.accounts.delete_sessions_by_sid(s)?;
        app.accounts.record_revoked_sid(s, &caller.actor)?;
    }
    Ok(serde_json::json!({"revoked": true, "scope": "current"}))
}

/// 显式 sid：幂等台账优先（重复吊销回 200，而不是 404），再做权限与本地/平台吊销。
async fn revoke_explicit_session(
    app: &Shared,
    caller: &Session,
    sid: &str,
) -> Result<serde_json::Value> {
    if app.accounts.was_revoked_sid(sid)? {
        return Ok(serde_json::json!({"revoked": true, "idempotent": true, "sid": sid}));
    }
    let Some(target) = app.accounts.session_by_sid(sid)? else {
        return Err(AdminError::NotFound);
    };
    if caller.role != Role::Superadmin && target.account_id != caller.account_id {
        return Err(AdminError::RevokeForbidden(format!(
            "只能吊销自己的会话；目标 sid={sid} 属于 {}",
            target.actor
        )));
    }

    // 本地桥接行 + 平台 access/refresh 链一并吊销（平台侧失败不阻断本地吊销）。
    app.accounts.delete_sessions_by_sid(sid)?;
    if let Some(issuer) = app.session_issuer() {
        if let Some(uid) = target.platform_user_id.as_deref() {
            let _ = issuer.revoke_sid_chain(uid, sid).await;
        }
    }
    app.accounts.record_revoked_sid(sid, &caller.actor)?;
    Ok(serde_json::json!({"revoked": true, "sid": sid}))
}
