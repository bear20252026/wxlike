//! **handler 层**（`call`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use crate::auth::Authed;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::validate;
use crate::PlatformState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_rtc::room::{EgressPlan, Track};

use crate::domain::call::{require_body_target, TargetBody, DEFAULT_CAPACITY};

pub(super) fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/call/{conv}", get(state))
        .route("/api/call/{conv}/start", post(start))
        .route("/api/call/{conv}/join", post(join))
        .route("/api/call/{conv}/leave", post(leave))
        .route("/api/call/{conv}/mute", post(mute))
        .route("/api/call/{conv}/mute-all", post(mute_all))
        .route("/api/call/{conv}/kick", post(kick))
        .route("/api/call/{conv}/lock", post(lock))
        .route("/api/call/{conv}/record", post(record))
        .route("/api/call/{conv}/hand", post(hand))
        .route("/api/call/{conv}/transfer", post(transfer))
        .route("/api/call/{conv}/egress", get(egress))
        .route("/api/call/{conv}/signal", post(post_signal))
        .route("/api/call/{conv}/signal", get(take_signals))
        .route("/api/call/{conv}/livekit-token", post(livekit_token))
}

#[derive(serde::Deserialize)]
pub struct StartBody {
    #[serde(default)]
    pub capacity: Option<usize>,
}

#[derive(serde::Deserialize)]
pub struct MuteBody {
    /// `mute` 必填；`mute-all` 不需要（全员）。
    #[serde(default)]
    pub target: Option<String>,
    /// "audio" | "video"
    pub track: String,
    pub muted: bool,
}

#[derive(serde::Deserialize)]
pub struct ToggleBody {
    pub value: bool,
}

#[derive(serde::Deserialize)]
pub struct LiveKitTokenBody {
    pub device_id: String,
}

#[derive(serde::Deserialize, Default)]
pub struct EgressQuery {
    #[serde(default)]
    pub estimate_bps: Option<u64>,
}

async fn livekit_token(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<LiveKitTokenBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let me = authed.user_id.clone();
    let device = body.device_id;
    let issued = async {
        let p = &platform;
        p.issue_livekit_token(&conv, &me, &device).await
    }
    .await?;
    Ok(Json(serde_json::json!({
        "url": issued.url,
        "token": issued.token,
        "room": issued.room,
        "identity": issued.identity,
        "device": issued.device,
        "expires_at_ms": issued.expires_at_ms,
        "engine": issued.engine,
    })))
}

async fn state(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let me = authed.user_id.clone();
    let conv_for_task = conv.clone();
    let view = async {
        let p = &platform;
        p.call_state(&conv_for_task, &me).await
    }
    .await?;
    match view {
        Some(view) => Ok(Json(serde_json::json!({
            "conv_id": view.conv_id,
            "live": view.live,
            "host": view.host,
            "locked": view.locked,
            "recording": view.recording,
            "participants": view.participants,
        }))),
        None => Ok(Json(serde_json::json!({
            "conv_id": conv, "live": false, "participants": []
        }))),
    }
}

async fn start(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    // 空 body 也合法（客户端只想用默认容量）。这里刻意不用 `Json<T>`：
    // 它会把空 body 直接判成 400，而"开房不带参数"是正常用法。
    body: axum::body::Bytes,
) -> std::result::Result<StatusCode, ApiError> {
    let capacity = if body.is_empty() {
        DEFAULT_CAPACITY
    } else {
        serde_json::from_slice::<StartBody>(&body)
            .ok()
            .and_then(|b| b.capacity)
            .unwrap_or(DEFAULT_CAPACITY)
    };
    let me = authed.user_id.clone();
    async {
        let p = &platform;
        p.start_call(&conv, &me, capacity).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn join(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    async {
        let p = &platform;
        p.join_call(&conv, &me).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn leave(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    async {
        let p = &platform;
        p.leave_call(&conv, &me)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn mute(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<MuteBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let raw = body
        .target
        .as_deref()
        .ok_or_else(|| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "target"))?;
    let target = validate::id(raw)?.to_string();
    let track = match body.track.as_str() {
        "audio" => Track::Audio,
        "video" => Track::Video,
        _ => return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "track")),
    };
    let me = authed.user_id.clone();
    let muted = body.muted;
    async {
        let p = &platform;
        p.mute_in_call(&conv, &me, &target, track, muted)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn mute_all(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<MuteBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let track = match body.track.as_str() {
        "audio" => Track::Audio,
        "video" => Track::Video,
        _ => return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "track")),
    };
    let me = authed.user_id.clone();
    let muted = body.muted;
    let affected = async {
        let p = &platform;
        p.mute_all_in_call(&conv, &me, track, muted)
    }
    .await?;
    Ok(Json(serde_json::json!({ "affected": affected })))
}

async fn kick(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<TargetBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let target = require_body_target(&body)?;
    let me = authed.user_id.clone();
    async {
        let p = &platform;
        p.kick_from_call(&conv, &me, &target)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn lock(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<ToggleBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    let value = body.value;
    async {
        let p = &platform;
        p.lock_call(&conv, &me, value)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn record(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<ToggleBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    let value = body.value;
    async {
        let p = &platform;
        p.record_call(&conv, &me, value)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn hand(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<ToggleBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let me = authed.user_id.clone();
    let value = body.value;
    async {
        let p = &platform;
        p.hand_in_call(&conv, &me, value)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn transfer(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(body): ApiJson<TargetBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let target = require_body_target(&body)?;
    let me = authed.user_id.clone();
    async {
        let p = &platform;
        p.transfer_call(&conv, &me, &target)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn post_signal(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    ApiJson(mut signal): ApiJson<wxlike_rtc::signal::Signal>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let me = authed.user_id.clone();
    // `from` 一律由服务端按登录身份改写，推送与队列一致，绝不透传伪造发送者。
    signal.from = me.clone();
    let pushed = signal.clone();
    let (conv_key, actor_key) = (conv.clone(), me.clone());
    let dropped = async {
        let p = &platform;
        p.post_call_signal(&conv_key, &actor_key, signal)
    }
    .await?;
    emit_room_signal(&platform, &conv, &me, &pushed).await;
    Ok(Json(serde_json::json!({ "dropped": dropped })))
}

/// 房间信令除保留兼容 HTTP 队列（老客户端轮询）外，也经 MqHub 瞬态
/// `rtc-signal` 帧直投在线收件人：跨实例部署时轮询会打到别的实例，实时
/// 连接才是跨节点可达的单一路径；不落库、不占 seq、离线不补。
async fn emit_room_signal(
    platform: &PlatformState,
    conv: &str,
    actor: &str,
    signal: &wxlike_rtc::signal::Signal,
) {
    let env = wxlike_core::Envelope {
        version: wxlike_core::PROTOCOL_VERSION,
        conv_id: conv.to_string(),
        sender: actor.to_string(),
        to: vec![signal.to.clone()],
        seq: 0,
        kind: wxlike_core::types::MsgKind::System,
        body: wxlike_core::types::MsgBody::Custom {
            kind: wxlike_rtc::signal::SIGNAL_KIND.to_string(),
            payload: serde_json::to_value(signal).unwrap_or_else(|_| serde_json::json!({})),
        },
        sent_at_ms: wxlike_core::types::now_ms(),
        msg_id: wxlike_core::Envelope::new_msg_id(),
        quote_of: None,
        receipt: None,
    };
    platform.emit(env).await;
}

async fn take_signals(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let me = authed.user_id.clone();
    let signals = async {
        let p = &platform;
        p.take_call_signals(&conv, &me)
    }
    .await?;
    Ok(Json(serde_json::json!({ "signals": signals })))
}

async fn egress(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    axum::extract::Query(q): axum::extract::Query<EgressQuery>,
) -> std::result::Result<Json<EgressPlan>, ApiError> {
    let me = authed.user_id.clone();
    let max_bps = q
        .estimate_bps
        .unwrap_or(wxlike_rtc::sfu::DEFAULT_MAX_EGRESS_BPS);
    let plan = async {
        let p = &platform;
        p.call_egress(&conv, &me, max_bps)
    }
    .await?;
    Ok(Json(plan))
}
