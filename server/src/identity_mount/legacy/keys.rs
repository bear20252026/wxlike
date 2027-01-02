//! `/api/keys`：发布一次性预密钥（publish）、取本人密钥包（own）、认领他人密钥（claim）。
//!
//! claim 保留原 AR-2/H-4 双闸：关系校验（只能领好友或同群成员，自己当然可以）+
//! 风控限流（按 `(caller,target)` 计数，Throttle/Deny 落 429）；关系校验、风控、
//! 认领、成功计数收进同一次阻塞执行，顺序不变。认领不到统一 404 `no such user`，
//! 不确认目标用户存在。

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_core::e2ee::PreKeyBundle;
use wxlike_platform::{AccountRecovery, ApiError};
use wxlike_risk::Action;

use crate::mount_common::actor_or_response;

use super::super::support::IdentityState;

pub(super) fn routes() -> Router<IdentityState> {
    Router::new()
        .route("/api/keys", post(publish).get(own))
        .route("/api/keys/{user_id}", get(claim))
}

async fn publish(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    let bundle: PreKeyBundle = serde_json::from_slice(&body)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid prekey bundle body"))?;
    s.platform
        .publish_keys(&me, &bundle)
        .await
        .map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn own(State(s): State<IdentityState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    let bundle: PreKeyBundle = s.platform.own_keys(&me).await.map_err(ApiError::from)?;
    Ok(Json(bundle).into_response())
}

async fn claim(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<Response, ApiError> {
    let me = match actor_or_response(&s.platform, &headers).await {
        Ok(me) => me,
        Err(resp) => return Ok(*resp),
    };
    let target = user_id;
    if me != target
        && !s
            .platform
            .may_claim_keys_of(&me, &target)
            .await
            .map_err(ApiError::from)?
    {
        // 404 而非 403：不确认"这个用户存在"，与 moments 的陌生人策略同款。
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such user"));
    }
    let risk_key = format!("{me}:{target}");
    s.platform
        .risk_gate(Action::ClaimKeys, &risk_key, None)
        .await
        .map_err(ApiError::from)?;
    let claimed = s
        .platform
        .claim_key(&target)
        .await
        .map_err(ApiError::from)?;
    // 成功的认领才计数：失败重试不该吃掉正常用户的配额。
    if claimed.is_some() {
        s.platform
            .risk_record(Action::ClaimKeys, &risk_key)
            .await
            .map_err(ApiError::from)?;
    }
    match claimed {
        Some(bundle) => Ok(Json(bundle).into_response()),
        None => Err(ApiError::new(StatusCode::NOT_FOUND, "no such user")),
    }
}
