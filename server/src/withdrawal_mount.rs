//! G06 提现只读面：`GET /api/withdrawals`、`GET /api/withdrawals/{id}`、
//! `GET /api/withdrawals/{id}/status`。
//!
//! 这是**只读投影**：通过共享的 `Commerce` 实例查询提现单（SQLite 与 PG 同一条
//! 接口），按平台会话 actor 过滤，不写任何表、不改账本历史分录（提现的创建/刷新/
//! 出款仍走既有 `commerce_mount` 的 `withdrawal.create/get/refresh` 动作）。
//!
//! 鉴权：平台会话；查不到属于他人或不存在的提现一律 404（不泄露存在性）。

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use wxlike_commerce::settlement::Withdrawal;
use wxlike_commerce::Commerce;
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_or_response, err_response};

#[derive(Clone)]
struct WithdrawalState {
    platform: PlatformState,
    commerce: Arc<Commerce>,
}

/// 装配提现只读路由；`Commerce` 已由 `commerce_mount` 装配（SQLite 或 PG）。
pub fn assemble(platform: &PlatformState, commerce: Arc<Commerce>) -> Router {
    let state = WithdrawalState {
        platform: platform.clone(),
        commerce,
    };
    Router::new()
        .route("/api/withdrawals", get(list_withdrawals))
        .route("/api/withdrawals/{id}", get(get_withdrawal))
        .route("/api/withdrawals/{id}/status", get(withdrawal_status))
        .with_state(state)
}

fn withdrawal_json(w: &Withdrawal) -> serde_json::Value {
    serde_json::json!({
        "id": w.id,
        "amount_minor": w.amount.minor(),
        "currency": w.amount.currency().as_str(),
        "status": w.status.as_str(),
        "provider_ref": w.provider_ref,
        "account_ref": w.account_ref,
        "created_at": w.created_at,
        "updated_at": w.updated_at
    })
}

/// `GET /api/withdrawals`：当前用户的提现申请列表（只读，按创建时间倒序，上限 100）。
async fn list_withdrawals(State(state): State<WithdrawalState>, headers: HeaderMap) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    let commerce = state.commerce.clone();
    let ran = tokio::task::spawn_blocking(move || commerce.list_withdrawals(&actor, 100)).await;

    match ran {
        Ok(Ok(items)) => {
            let items: Vec<serde_json::Value> = items.iter().map(withdrawal_json).collect();
            (
                StatusCode::OK,
                Json(serde_json::json!({ "withdrawals": items })),
            )
                .into_response()
        }
        Ok(Err(_)) | Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

/// `GET /api/withdrawals/{id}`：详情（必须属于当前用户，否则 404）。
async fn get_withdrawal(
    State(state): State<WithdrawalState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    let commerce = state.commerce.clone();
    let ran = tokio::task::spawn_blocking(move || commerce.withdrawal(&actor, &id).ok()).await;

    match ran {
        Ok(Some(value)) => (StatusCode::OK, Json(withdrawal_json(&value))).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

/// `GET /api/withdrawals/{id}/status`：状态投影（只读，按用户过滤）。
async fn withdrawal_status(
    State(state): State<WithdrawalState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    let commerce = state.commerce.clone();
    let ran = tokio::task::spawn_blocking(move || {
        commerce.withdrawal(&actor, &id).ok().map(|w| {
            serde_json::json!({
                "id": w.id,
                "status": w.status.as_str(),
                "provider_ref": w.provider_ref,
                "updated_at": w.updated_at
            })
        })
    })
    .await;

    match ran {
        Ok(Some(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}
