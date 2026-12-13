//! P0 设备注册与远程下线（平台层）：
//! * `GET /api/devices` 列出本人设备（device_id/platform/last_seen/push_enabled，
//!   不含 token 明文）；
//! * `DELETE /api/devices/{device_id}` 撤销该设备会话 token，后续请求 401；
//! * 只能下线自己的设备：跨用户命中 0 行 → 404（不泄露存在性）；
//! * 推送占位 id `push:{platform}` 可清理推送注册行。

mod common;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_platform::AccountSessions;

use common::{app, call, platform, req, signup};

#[tokio::test]
async fn list_is_sanitized_and_revoke_invalidates_token() {
    let state = platform();
    let app = app(state.clone());
    let (alice, alice_token) = signup(&app, "alice").await;
    let (_bob, bob_token) = signup(&app, "bob").await;

    // 为 alice 签发一台带 device_id 的登录会话（模拟一台安卓设备）。
    let dev_token = state
        .create_session_for_device(&alice, 60_000, "dev-alice-1", "android", "127.0.0.1")
        .expect("device session");

    // 注册推送 token（registerPushToken 语义不变）。
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/devices",
            Some(json!({"platform": "android", "device_token": "push-secret-1"})),
            Some(&alice_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 列表：含设备、脱敏、push_enabled=true、current=true。
    let (status, body) = call(&app, req("GET", "/api/devices", None, Some(&dev_token))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body.as_array().unwrap();
    let dev = rows
        .iter()
        .find(|r| r["device_id"] == "dev-alice-1")
        .expect("应列出登录设备 dev-alice-1");
    assert_eq!(dev["platform"], "android");
    assert_eq!(dev["push_enabled"], true);
    assert_eq!(dev["current"], true);
    assert!(dev["last_seen"].is_number());
    assert!(
        dev.get("device_token").is_none(),
        "列表不得回传推送 token 明文：{body}"
    );
    assert!(
        !body.to_string().contains("push-secret-1"),
        "响应体不得包含 token 明文：{body}"
    );

    // 跨用户下线 alice 的设备 → 404，且不影响 alice 设备仍可用。
    let (status, body) = call(
        &app,
        req("DELETE", "/api/devices/dev-alice-1", None, Some(&bob_token)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨用户下线必须 404：{body}");
    let (status, _) = call(&app, req("GET", "/api/devices", None, Some(&dev_token))).await;
    assert_eq!(status, StatusCode::OK, "跨用户下线不得误伤 alice 会话");

    // alice 本人下线该设备 → 204。
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            "/api/devices/dev-alice-1",
            None,
            Some(&alice_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 被下线的会话 token 后续请求一律 401（真正失效，不是只改标记）。
    let (status, body) = call(&app, req("GET", "/api/devices", None, Some(&dev_token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    // 不存在的设备 → 404。
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            "/api/devices/does-not-exist",
            None,
            Some(&alice_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn push_only_registration_can_be_removed() {
    let state = platform();
    let app = app(state.clone());
    let (_alice, token) = signup(&app, "alice").await;

    // 仅有推送注册、没有存活登录会话：列表出现 push:<platform> 占位。
    call(
        &app,
        req(
            "POST",
            "/api/devices",
            Some(json!({"platform": "ios", "device_token": "ios-token"})),
            Some(&token),
        ),
    )
    .await;
    let (status, body) = call(&app, req("GET", "/api/devices", None, Some(&token))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.as_array()
            .unwrap()
            .iter()
            .any(|r| r["device_id"] == "push:ios"),
        "应有 push:ios 占位：{body}"
    );

    // DELETE push:ios 清理推送注册行。
    let (status, _) = call(
        &app,
        req("DELETE", "/api/devices/push:ios", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = call(&app, req("GET", "/api/devices", None, Some(&token))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !body
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["device_id"] == "push:ios"),
        "push:ios 应被删除：{body}"
    );
}

#[tokio::test]
async fn delete_requires_auth() {
    let app = app(platform());
    let (status, _) = call(&app, req("DELETE", "/api/devices/dev-x", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
