//! 摇一摇（G07-03）：发起、加入、查状态、取消与双边确认。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use wxlike_discovery::matching::{MatchOutcome, MotionSample};

use crate::mount_common::{actor_or_response, authed_json, err_response};

use super::common::discovery_reply;
use super::DiscoveryState;

/// `POST /api/v1/shake/start`：`{"magnitude_g", "sampled_at_ms": 可选}`。
/// 有时限窗口；域内校验加速度与采样新鲜度。
pub(super) async fn shake_start(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(magnitude_g) = payload["magnitude_g"].as_f64() else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let sampled_at_ms = payload["sampled_at_ms"]
        .as_i64()
        .unwrap_or_else(|| wxlike_core::types::now_ms() as i64);
    discovery_reply(state.shake.start(&actor, MotionSample { magnitude_g, sampled_at_ms }).await.map(|ticket| {
        serde_json::json!({"ticket_id": ticket.id, "expires_at_ms": ticket.expires_at_ms})
    }))
}

/// `POST /api/v1/shake/{ticket_id}/join`：加入仍在时限内的窗口（单对方）。
pub(super) async fn shake_join(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(ticket_id): Path<String>,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    discovery_reply(
        state
            .shake
            .join(&actor, &ticket_id)
            .await
            .map(|id| serde_json::json!({"proposal_id": id})),
    )
}

/// `GET /api/v1/shake/{ticket_id}`：读窗口状态（过期 → 404；非参与者 → 403）。
pub(super) async fn shake_ticket(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(ticket_id): Path<String>,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    match state.shake.ticket_for(&actor, &ticket_id).await {
        Ok(Some(ticket)) => (StatusCode::OK, Json(serde_json::json!({
            "ticket_id": ticket.id, "user_id": ticket.user_id, "expires_at_ms": ticket.expires_at_ms,
        }))).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
        Err(err) => discovery_reply(Err(err)),
    }
}

/// `DELETE /api/v1/shake/{ticket_id}/cancel`：取消窗口（参与者限定）。
pub(super) async fn shake_cancel(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(ticket_id): Path<String>,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    discovery_reply(
        state
            .shake
            .cancel(&actor, &ticket_id)
            .await
            .map(|()| serde_json::json!({"cancelled": true})),
    )
}

/// `POST /api/v1/shake/proposals/{proposal_id}/confirm`：双边确认才产生匹配。
pub(super) async fn shake_confirm(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(proposal_id): Path<String>,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    discovery_reply(state.shake.confirm(&actor, &proposal_id).await.map(|outcome| match outcome {
        MatchOutcome::Pending { needs_host, needs_guest } => serde_json::json!({
            "state": "pending", "needs_host": needs_host, "needs_guest": needs_guest,
        }),
        MatchOutcome::Matched(record) => serde_json::json!({
            "state": "matched", "match_id": record.id, "users": record.users, "matched_at_ms": record.matched_at_ms,
        }),
    }))
}
