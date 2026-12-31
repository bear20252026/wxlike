//! **handler 层**（`live`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use crate::auth::Authed;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::PlatformState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::domain::live::{LiveState, StartReply, INGEST_TTL_MS};

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/live/{channel}/start", post(start))
        .route("/api/live/{channel}/stop", post(stop))
        .route("/api/live/{channel}", get(state))
        .route("/api/live/{channel}/join", post(join))
        .route("/api/live/{channel}/leave", post(leave))
        .route("/api/live/{channel}/danmaku", post(danmaku))
        .route("/api/live/ingest/authorize", post(authorize_ingest))
}

#[derive(Deserialize)]
struct StartBody {
    #[serde(default)]
    recording: bool,
}

#[derive(Deserialize)]
struct DanmakuBody {
    text: String,
}

#[derive(Deserialize)]
struct IngestAuthBody {
    stream_key: String,
    token: String,
}

async fn start(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(channel): Path<String>,
    ApiJson(body): ApiJson<StartBody>,
) -> std::result::Result<Json<StartReply>, ApiError> {
    let actor = authed.user_id.clone();
    let recording = body.recording;
    let session = async {
        let p = &platform;
        p.start_live(&channel, &actor, recording).await
    }
    .await?;
    // 凭据签名绑定公开 channel_id 与私有 stream_key（#669 HIGH #4）：
    // 边缘按路径 channel + 请求头 stream_key 验签，A 频道 token 不能推 B 频道。
    let token = platform.ingest_token(&session.channel_id, &session.stream_key, INGEST_TTL_MS);
    let base = std::env::var("WXLIKE_RTMP_BASE")
        .unwrap_or_else(|_| "rtmp://127.0.0.1:1935/live".to_string());
    let ingest_url = format!("{base}/{}", session.stream_key);
    Ok(Json(StartReply {
        session,
        ingest_token: token,
        ingest_url,
    }))
}

async fn stop(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(channel): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    async {
        let p = &platform;
        p.stop_live(&channel, &actor).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn state(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(channel): Path<String>,
) -> std::result::Result<Json<LiveState>, ApiError> {
    let actor = authed.user_id.clone();
    let live = async {
        let p = &platform;
        p.live_state(&channel, &actor).await
    }
    .await?;
    Ok(Json(live))
}

async fn join(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(channel): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let viewers = async {
        let p = &platform;
        p.join_live(&channel, &actor).await
    }
    .await?;
    Ok(Json(serde_json::json!({ "viewers": viewers })))
}

async fn leave(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(channel): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let viewers = async {
        let p = &platform;
        p.leave_live(&channel, &actor).await
    }
    .await?;
    Ok(Json(serde_json::json!({ "viewers": viewers })))
}

async fn danmaku(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(channel): Path<String>,
    ApiJson(body): ApiJson<DanmakuBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let delivered = platform
        .send_danmaku(&channel, &authed.user_id, &body.text)
        .await?;
    Ok(Json(serde_json::json!({ "delivered": delivered })))
}

/// RTMP `on_publish` 回调：ingest 节点持共享 secret 调用，无用户 token。
async fn authorize_ingest(
    State(platform): State<PlatformState>,
    ApiJson(body): ApiJson<IngestAuthBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let stream_key = body.stream_key;
    let token = body.token;
    let now = wxlike_core::types::now_ms();
    async {
        let p = &platform;
        p.verify_ingest(&stream_key, &token, now).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
