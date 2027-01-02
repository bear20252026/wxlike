//! 位置 / 附近（G07-03）：opt-in、粗网格发布、附近、拉黑与举报。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use wxlike_discovery::geo::{DistanceBand, NearbyPeer, NearbyRelation, PresenceView, Visibility};
// #684 3B-2f：好友/拉黑事实经 Platform 关系事实端口（rel_* 助手）访问。
use wxlike_platform::{PlatformState, RelationFacts};

use crate::mount_common::{actor_or_response, authed_json, err_response};

use super::common::discovery_reply;
use super::DiscoveryState;

/// 附近可见性的平台关系适配：复用平台 friends/blocks 只读查询（不写关系表）。
///
/// 好友关系查询失败按"非好友"处理（Friends 在场对其隐藏）；任一方向拉黑查询失败
/// 按"已拉黑"处理（fail-closed），与 content_mount 的 `PlatformRelationGraph` 同口径，
/// 不能把存储故障当成"是好友/未拉黑"而放行附近结果（#654 HIGH discovery）。
pub(super) struct PlatformNearbyRelations {
    platform: PlatformState,
}

impl PlatformNearbyRelations {
    pub(super) fn new(platform: PlatformState) -> Self {
        Self { platform }
    }
}

#[async_trait::async_trait]
impl NearbyRelation for PlatformNearbyRelations {
    async fn is_friend(&self, a: &str, b: &str) -> bool {
        match self.platform.are_friends(a, b).await {
            Ok(is_friend) => is_friend,
            Err(err) => {
                tracing::warn!("discovery nearby is_friend 查询失败，按非好友过滤: {err}");
                false
            }
        }
    }

    async fn blocked_either(&self, a: &str, b: &str) -> bool {
        match (
            self.platform.is_blocked(a, b).await,
            self.platform.is_blocked(b, a).await,
        ) {
            (Ok(forward), Ok(reverse)) => forward || reverse,
            // 任一方向存储失败即 fail-closed：不能在故障时放行被拉黑者。
            _ => true,
        }
    }
}

/// `POST /api/v1/nearby/opt-in`：`{"enabled": bool}`。位置默认关闭，显式授权。
pub(super) async fn geo_opt_in(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(enabled) = payload["enabled"].as_bool() else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(
        state
            .geo
            .set_opt_in(&actor, enabled)
            .await
            .map(|()| serde_json::json!({"enabled": enabled})),
    )
}

/// `POST /api/v1/nearby/presence`：发布粗网格位置。
/// `{"lat", "lng", "visibility": "everyone"|"friends", "ttl_ms": 可选}`。
pub(super) async fn geo_publish(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (Some(lat), Some(lng)) = (payload["lat"].as_f64(), payload["lng"].as_f64()) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let visibility = match payload["visibility"].as_str().unwrap_or("friends") {
        "friends" => Visibility::Friends,
        "everyone" => Visibility::Everyone,
        _ => return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"),
    };
    discovery_reply(
        state
            .geo
            .publish(&actor, lat, lng, visibility, payload["ttl_ms"].as_i64())
            .await
            .map(presence_json),
    )
}

/// `GET /api/v1/nearby/presence`：读自己的可发现状态；没有发布过 → 404。
pub(super) async fn geo_presence(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    match state.geo.presence(&actor).await {
        Some(view) => (StatusCode::OK, Json(presence_json(view))).into_response(),
        None => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
    }
}

/// `DELETE /api/v1/nearby/presence`：撤回授权，立即删除可发现状态。
pub(super) async fn geo_revoke(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    discovery_reply(
        state
            .geo
            .revoke(&actor)
            .await
            .map(|()| serde_json::json!({"revoked": true})),
    )
}

/// `POST /api/v1/nearby`：附近的人。`{"lat", "lng", "radius_m"}`；
/// 只回粗网格与距离档，永不回精确坐标/精确距离。
pub(super) async fn geo_nearby(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (Some(lat), Some(lng), Some(radius_m)) = (
        payload["lat"].as_f64(),
        payload["lng"].as_f64(),
        payload["radius_m"].as_f64(),
    ) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(
        state.geo.nearby(&actor, lat, lng, radius_m).await.map(
            |peers| serde_json::json!({"peers": peers.iter().map(peer_json).collect::<Vec<_>>()}),
        ),
    )
}

/// `POST /api/v1/nearby/block`：拉黑（双向从附近结果中过滤）。`{"target"}`。
pub(super) async fn geo_block(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(target) = payload["target"].as_str() else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(
        state
            .geo
            .block(&actor, target)
            .await
            .map(|()| serde_json::json!({"blocked": true})),
    )
}

/// `POST /api/v1/nearby/report`：骚扰举报（可追溯）。`{"target", "reason"}`。
pub(super) async fn geo_report(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (Some(target), Some(reason)) = (payload["target"].as_str(), payload["reason"].as_str())
    else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(state.geo.report(&actor, target, reason).await.map(|record| serde_json::json!({
        "target": record.target, "reason": record.reason, "reported_at_ms": record.reported_at_ms,
    })))
}

fn presence_json(view: PresenceView) -> serde_json::Value {
    serde_json::json!({
        "cell": {"lat_idx": view.cell.lat_idx, "lng_idx": view.cell.lng_idx},
        "visibility": visibility_str(view.visibility),
        "expires_at_ms": view.expires_at_ms,
        "updated_at_ms": view.updated_at_ms,
    })
}

fn visibility_str(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Friends => "friends",
        Visibility::Everyone => "everyone",
    }
}

fn peer_json(peer: &NearbyPeer) -> serde_json::Value {
    serde_json::json!({
        "user_id": peer.user_id,
        "cell": {"lat_idx": peer.cell.lat_idx, "lng_idx": peer.cell.lng_idx},
        "distance_band": band_str(peer.distance_band),
    })
}

fn band_str(band: DistanceBand) -> &'static str {
    match band {
        DistanceBand::Under500m => "under_500m",
        DistanceBand::Under1Km => "under_1km",
        DistanceBand::Under3Km => "under_3km",
        DistanceBand::Under10Km => "under_10km",
    }
}
