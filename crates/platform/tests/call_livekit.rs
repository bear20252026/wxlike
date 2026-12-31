//! LiveKit 入房凭证端点的真实 HTTP 契约（ADR-25 接线）。
//!
//! 覆盖：显式启用 LiveKit 后房间确实以 LiveKit 引擎创建、端点返回可验签 JWT、
//! 服务端静音降级为 `canPublish=false`、群外用户被拒、str0m 兼容画像明确拒绝。

mod common;

use common::{app, call, platform, req, signup, PlatformRelExt};
use serde_json::json;
use wxlike_platform::Platform;
use wxlike_rtc::room::MediaEngine;
use wxlike_rtc::token::{ApiKeyPair, LiveKitIssuer, MediaScope};

const KEY: &str = "devkey";
const SECRET: &str = "0123456789abcdef0123456789abcdef";

fn livekit_state() -> wxlike_platform::PlatformState {
    Platform::in_memory()
        .expect("platform")
        .with_rtc_livekit("wss://livekit.example.test/", KEY, SECRET)
        .expect("livekit config")
        .shared()
}

fn verifier() -> LiveKitIssuer {
    LiveKitIssuer::new(ApiKeyPair::new(KEY, SECRET.as_bytes()).expect("key pair"))
}

#[tokio::test]
async fn livekit_room_issues_scoped_token_and_respects_mute() {
    let state = livekit_state();
    let app = app(state.clone());
    let (alice, ta) = signup(&app, "lk-alice").await;
    let (bob, tb) = signup(&app, "lk-bob").await;
    let (dave, td) = signup(&app, "lk-dave").await;
    let conv = state
        .create_group(&alice, "LiveKit 群", std::slice::from_ref(&bob))
        .await
        .expect("create group");

    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{conv}/start"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{conv}/join"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 204, "{body}");

    // 主持人静音 bob：随后签发的 LiveKit token 必须降级为不能发布。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/call/{conv}/mute"),
            Some(json!({"target": bob, "track": "audio", "muted": true})),
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, 204, "{body}");

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/call/{conv}/livekit-token"),
            Some(json!({"device_id": "desktop-tauri"})),
            Some(&tb),
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["url"], json!("wss://livekit.example.test"));
    assert_eq!(body["identity"], json!(bob));
    assert_eq!(body["device"], json!("desktop-tauri"));
    assert_eq!(body["engine"], json!("livekit"));
    let token = body["token"].as_str().expect("token");
    let claims = verifier()
        .verify(token, wxlike_core::types::now_ms())
        .expect("token verifies with server api key");
    assert_eq!(claims.video.room, body["room"].as_str().expect("room"));
    assert_eq!(claims.wxlike.scope, MediaScope::Call);
    assert_eq!(claims.wxlike.engine, MediaEngine::LiveKit.name());
    assert!(
        !claims.video.can_publish(),
        "muted participant cannot publish"
    );
    assert!(
        !claims.video.can_publish_data(),
        "data channel stays closed"
    );

    // 重复请求 token：设备席位幂等，不重复增员。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/call/{conv}/livekit-token"),
            Some(json!({"device_id": "desktop-tauri"})),
            Some(&tb),
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");

    // 群外用户与畸形设备号都在签发前被拒。
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/call/{conv}/livekit-token"),
            Some(json!({"device_id": "desktop-tauri"})),
            Some(&td),
        ),
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/call/{conv}/livekit-token"),
            Some(json!({"device_id": "bad device/../../x"})),
            Some(&tb),
        ),
    )
    .await;
    assert!(
        status.is_client_error(),
        "malformed device rejected: {status}"
    );
    let _ = dave;
}

#[tokio::test]
async fn default_str0m_profile_rejects_livekit_token_without_mixing_engines() {
    let state = platform();
    let app = app(state.clone());
    let (alice, ta) = signup(&app, "str0m-alice").await;
    let (bob, tb) = signup(&app, "str0m-bob").await;
    let conv = state
        .create_group(&alice, "str0m 群", &[bob])
        .await
        .expect("create group");
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{conv}/start"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/call/{conv}/livekit-token"),
            Some(json!({"device_id": "web-browser"})),
            Some(&tb),
        ),
    )
    .await;
    assert_eq!(status, 409, "{body}");
}
