//! #684 Stage 3B-2：迁入 `identity_mount` 的旧 identity HTTP 面（devices / keys /
//! captcha / recovery）路由装配、鉴权与认证行为测试（SQLite 内存栈，不依赖 PG）。
//!
//! 覆盖：
//! * `POST /api/captcha` 公开且返回稳定挑战形状；
//! * `/api/devices`、`/api/keys`、`/api/recovery/code` 无会话一律 401；
//! * `POST /api/recovery/reset` 坏 JSON → 400，合法体走业务错误而非路由 404；
//! * 旧 `/api/qr/tickets/*` secret 流已按口径收敛到 `/api/qr/login*`，旧路径 404；
//! * 认证态 devices：注册 204、列表脱敏（不回推送 token/会话密钥字段）、跨用户
//!   下线 404、本人下线 204 且会话失效、推送占位可删；
//! * 认证态 keys：publish 204、own 200、self claim 200、耗尽返回 200 空 OTK 列表、
//!   陌生人无关系 404、风控限流 429；
//! * 认证态 recovery：2FA 已启用时签发恢复码 412；reset 错误码记失败、正确码成功清账。
//!
//! 真实 PG 链路（含 QR PKCE）见 `pg_identity_http.rs`；本文件只锁迁移后的
//! 路由存在性、鉴权前置与迁移语义，不重复域逻辑单测。

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use hmac::{Hmac, Mac as _};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use sha1::Sha1;
use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};
use tower::ServiceExt as _;
use wxlike_core::e2ee::{Crypto, Device, PreKeyBundle};
use wxlike_platform::{AccountRecovery, AccountSessions, Platform, PlatformOptions, PlatformState};
use wxlike_risk::Action;
use wxlike_server::identity_mount;

fn peer() -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 54321)))
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri).extension(peer());
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let request = if let Some(value) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&value).expect("serialize body"),
            ))
            .expect("build request")
    } else {
        builder.body(Body::empty()).expect("build request")
    };
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("oneshot response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn send_bytes(
    app: &Router,
    method: &str,
    uri: &str,
    raw: &[u8],
    token: Option<&str>,
) -> StatusCode {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .extension(peer())
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let request = builder
        .body(Body::from(raw.to_vec()))
        .expect("build request");
    app.clone()
        .oneshot(request)
        .await
        .expect("oneshot response")
        .status()
}

/// 仅装配 `identity_mount`（迁移面），用于路由存在性/匿名前置冒烟。
fn test_app() -> Router {
    let platform = Platform::in_memory().expect("in-memory platform").shared();
    identity_mount::assemble(&platform).expect("assemble identity_mount router")
}

/// 合并栈：`Platform::router`（`/api/register`、`/api/2fa/*` 等平台面）+
/// `identity_mount`（迁移后的 devices/keys/recovery）。迁移路由已从
/// `Platform::router` 移除，故无重复挂载。返回平台句柄供测试播种（设备会话、风控计数）。
fn test_stack() -> (Router, PlatformState) {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        ..Default::default()
    };
    let platform = Platform::in_memory_with(opts).expect("in-memory platform");
    let state = platform.shared();
    let identity = identity_mount::assemble(&state).expect("assemble identity_mount router");
    let app = Platform::router(state.clone()).merge(identity);
    (app, state)
}

async fn signup(app: &Router, name: &str) -> (String, String) {
    let (status, body) = send(
        app,
        "POST",
        "/api/register",
        Some(json!({"name": name, "password": "pw"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "signup {name}: {body}");
    (
        body["user_id"].as_str().unwrap().to_string(),
        body["token"].as_str().unwrap().to_string(),
    )
}

/// 与平台 `totp_verify` 同参数（SHA1 / 6 位 / 30 秒步长）的测试侧 TOTP 生成。
fn totp_now(secret_base32: &str) -> String {
    let key = base32_decode(secret_base32).expect("valid base32 secret");
    let counter = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        / 30;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).expect("hmac key");
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = (digest[19] & 0x0f) as usize;
    let code = (u32::from_be_bytes([
        digest[offset],
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]) & 0x7fff_ffff)
        % 1_000_000;
    format!("{code:06}")
}

fn base32_decode(input: &str) -> Result<Vec<u8>, ()> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut bits: u32 = 0;
    let mut nbits = 0;
    let mut out = Vec::new();
    for c in input.chars() {
        if c == '=' {
            break;
        }
        let v = ALPHABET.iter().position(|&a| a == c as u8).ok_or(())? as u32;
        bits = (bits << 5) | v;
        nbits += 5;
        if nbits >= 8 {
            nbits -= 8;
            out.push((bits >> nbits) as u8);
            bits &= (1u32 << nbits) - 1;
        }
    }
    Ok(out)
}

#[tokio::test]
async fn captcha_is_public_and_returns_challenge_shape() {
    let app = test_app();
    let (status, body) = send(&app, "POST", "/api/captcha", Some(json!({})), None).await;
    assert_eq!(status, StatusCode::OK, "captcha 应公开可访问：{body}");
    assert!(body["challenge_id"].as_str().is_some());
    assert!(body["question"].as_str().is_some());
    assert_eq!(body["expires_in_ms"].as_u64(), Some(5 * 60 * 1000));
}

#[tokio::test]
async fn device_key_and_recovery_code_routes_require_session() {
    let app = test_app();
    let cases = [
        ("GET", "/api/devices"),
        ("POST", "/api/devices"),
        ("GET", "/api/keys"),
        ("POST", "/api/keys"),
        ("GET", "/api/keys/alice"),
        ("POST", "/api/recovery/code"),
    ];
    for (method, uri) in cases {
        let (status, body) = send(&app, method, uri, Some(json!({})), None).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {uri} 无会话应 401，实际 {status}：{body}"
        );
    }
}

#[tokio::test]
async fn recovery_reset_parses_body_and_reports_business_error() {
    let app = test_app();
    // 坏 JSON 在 handler 解析阶段即 400（路由存在，不是 404）。
    let status = send_bytes(&app, "POST", "/api/recovery/reset", b"{not-json", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 合法 JSON、未知用户：应进入风控/恢复码业务路径并返回 4xx，而非路由缺失 404。
    let (status, body) = send(
        &app,
        "POST",
        "/api/recovery/reset",
        Some(json!({
            "name": "nobody",
            "recovery_code": "0000-0000-0000-0000",
            "new_password": "new-password",
        })),
        None,
    )
    .await;
    assert!(
        matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::PRECONDITION_REQUIRED
                | StatusCode::NOT_FOUND
        ),
        "reset 路由应存在并走业务错误，实际 {status}：{body}"
    );
}

#[tokio::test]
async fn legacy_qr_tickets_routes_are_removed() {
    let app = test_app();
    let (status, _) = send(&app, "POST", "/api/qr/tickets", Some(json!({})), None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "旧 /api/qr/tickets 必须收敛删除"
    );
    let (status, _) = send(&app, "GET", "/api/qr/tickets/qid", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // 新 PKCE 入口仍在（公开建票），证明是收敛而非整体移除 QR 登录。
    let (status, _) = send(&app, "POST", "/api/qr/login", Some(json!({})), None).await;
    assert_ne!(status, StatusCode::NOT_FOUND, "/api/qr/login 必须保留");
}

// ---- 认证态：devices -------------------------------------------------------

#[tokio::test]
async fn devices_register_list_sanitize_revoke_and_cross_user_404() {
    let (app, state) = test_stack();
    let (alice, alice_tok) = signup(&app, "alice").await;
    let (_bob, bob_tok) = signup(&app, "bob").await;

    // 注册推送 token → 204。
    let (status, body) = send(
        &app,
        "POST",
        "/api/devices",
        Some(json!({"platform": "android", "device_token": "push-secret-1"})),
        Some(&alice_tok),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "register: {body}");

    // 坏 JSON 在解析阶段 400。
    let status = send_bytes(&app, "POST", "/api/devices", b"{bad", Some(&alice_tok)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 为 alice 签发一台带 device_id 的登录会话（模拟安卓设备）。
    let dev_tok = state
        .create_session_for_device(&alice, 60_000, "dev-alice-1", "android", "127.0.0.1")
        .await
        .expect("device session");

    // 列表：含登录设备与推送占位，脱敏（无推送 token / 会话密钥字段）。
    let (status, body) = send(&app, "GET", "/api/devices", None, Some(&dev_tok)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = body.as_array().expect("devices array");
    let dev = rows
        .iter()
        .find(|r| r["device_id"] == "dev-alice-1")
        .expect("应列出登录设备 dev-alice-1");
    assert_eq!(dev["platform"], "android");
    assert_eq!(dev["current"], true);
    assert!(
        dev.get("device_token").is_none(),
        "列表不得回传推送 token：{body}"
    );
    // 同平台存活会话已匹配推送注册：push_enabled=true，不再重复列 push 占位。
    assert_eq!(
        dev["push_enabled"], true,
        "android 存活会话应匹配推送注册：{body}"
    );
    assert!(
        !rows.iter().any(|r| r["device_id"] == "push:android"),
        "已有同平台存活会话时不应重复列 push:android 占位：{body}"
    );
    assert!(
        !body.to_string().contains("push-secret-1"),
        "响应体不得包含推送 token 明文：{body}"
    );
    for forbidden in [
        "token",
        "password",
        "password_hash",
        "session_token",
        "secret",
        "private_key",
        "identity_signing",
        "ciphertext",
    ] {
        for row in rows {
            assert!(
                !row.as_object().unwrap().contains_key(forbidden),
                "设备列表回吐了凭证类字段 `{forbidden}`：{body}"
            );
        }
    }

    // 跨用户下线 → 404，且不影响 alice 设备会话。
    let (status, body) = send(
        &app,
        "DELETE",
        "/api/devices/dev-alice-1",
        None,
        Some(&bob_tok),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "跨用户下线必须 404：{body}");
    let (status, _) = send(&app, "GET", "/api/devices", None, Some(&dev_tok)).await;
    assert_eq!(status, StatusCode::OK, "跨用户下线不得误伤 alice 会话");

    // 本人下线 → 204，被撤销会话后续 401。
    let (status, _) = send(
        &app,
        "DELETE",
        "/api/devices/dev-alice-1",
        None,
        Some(&alice_tok),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = send(&app, "GET", "/api/devices", None, Some(&dev_tok)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "被下线会话应失效：{body}");

    // 不存在的设备 → 404。
    let (status, _) = send(
        &app,
        "DELETE",
        "/api/devices/does-not-exist",
        None,
        Some(&alice_tok),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn push_only_device_registration_can_be_removed() {
    let (app, _state) = test_stack();
    let (_alice, token) = signup(&app, "alice").await;

    let (status, _) = send(
        &app,
        "POST",
        "/api/devices",
        Some(json!({"platform": "ios", "device_token": "ios-token"})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = send(&app, "GET", "/api/devices", None, Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.as_array()
            .unwrap()
            .iter()
            .any(|r| r["device_id"] == "push:ios"),
        "应有 push:ios 占位：{body}"
    );

    let (status, _) = send(&app, "DELETE", "/api/devices/push:ios", None, Some(&token)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = send(&app, "GET", "/api/devices", None, Some(&token)).await;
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

// ---- 认证态：keys ----------------------------------------------------------

#[tokio::test]
async fn keys_publish_own_claim_self_drained_and_stranger_404() {
    let (app, state) = test_stack();
    let (alice, alice_tok) = signup(&app, "alice").await;
    let (bob, bob_tok) = signup(&app, "bob").await;

    // 只发布 1 把 OTK：第一次认领即耗尽，才能覆盖耗尽分支。
    let bundle = Crypto::new(Device::new()).bundle_limited(&alice, 1);

    // publish → 204。
    let (status, body) = send(
        &app,
        "POST",
        "/api/keys",
        Some(serde_json::to_value(&bundle).unwrap()),
        Some(&alice_tok),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "publish: {body}");

    // 坏 JSON → 400（解析臂）。
    let status = send_bytes(&app, "POST", "/api/keys", b"{bad", Some(&alice_tok)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // own → 200，回本人密钥包。
    let (status, body) = send(&app, "GET", "/api/keys", None, Some(&alice_tok)).await;
    assert_eq!(status, StatusCode::OK, "own: {body}");
    let own: PreKeyBundle = serde_json::from_value(body).expect("own bundle");
    assert_eq!(own.user_id, alice);

    // self claim（me == target 跳过关系闸）→ 200，返回一个 OTK。
    let (status, body) = send(
        &app,
        "GET",
        &format!("/api/keys/{alice}"),
        None,
        Some(&alice_tok),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "self claim: {body}");
    let claimed: PreKeyBundle = serde_json::from_value(body).expect("claimed bundle");
    assert_eq!(claimed.user_id, alice);
    assert_eq!(claimed.identity, bundle.identity);
    assert_eq!(claimed.one_time_keys.len(), 1);

    // 再次认领：OTK 已耗尽 → 200 + 空 one_time_keys（契约：耗尽返回空列表供客户端补充）。
    let (status, body) = send(
        &app,
        "GET",
        &format!("/api/keys/{alice}"),
        None,
        Some(&alice_tok),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "耗尽后仍应返回空 OTK 列表：{body}");
    let drained: PreKeyBundle = serde_json::from_value(body).expect("drained bundle");
    assert!(
        drained.one_time_keys.is_empty(),
        "耗尽后 one_time_keys 应为空：{drained:?}"
    );

    // 陌生人无好友/同群关系 → 关系闸先于风控返回 404（不确认目标存在）。
    let (status, body) = send(
        &app,
        "GET",
        &format!("/api/keys/{alice}"),
        None,
        Some(&bob_tok),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "陌生人认领必须 404：{body}");

    // 认领请求只要通过关系/风控闸并命中已有 bundle（含耗尽返回 200）就计数：
    // self claim 两次记 2 次；陌生人在关系闸被拒（risk_gate 之前）不计数。
    let now = wxlike_core::types::now_ms();
    assert_eq!(
        state
            .risk()
            .count(Action::ClaimKeys, &format!("{alice}:{alice}"), now)
            .unwrap(),
        2,
        "两次 self claim（含耗尽返回空列表）都应记 ClaimKeys 计数"
    );
    assert_eq!(
        state
            .risk()
            .count(Action::ClaimKeys, &format!("{bob}:{alice}"), now)
            .unwrap(),
        0,
        "陌生人在关系闸被拒，不应产生风控计数"
    );
}

#[tokio::test]
async fn keys_claim_risk_throttle_returns_429() {
    let (app, state) = test_stack();
    let (alice, alice_tok) = signup(&app, "alice").await;

    // 预置 ClaimKeys 风控计数到限流阈值（默认 throttle=30）；self claim 关系闸
    // 放行后命中 risk_gate → Throttle → 429。
    let risk_key = format!("{alice}:{alice}");
    for _ in 0..35 {
        state
            .risk_record(Action::ClaimKeys, &risk_key)
            .await
            .expect("risk record");
    }

    let (status, body) = send(
        &app,
        "GET",
        &format!("/api/keys/{alice}"),
        None,
        Some(&alice_tok),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "风控限流应 429：{body}"
    );
}

// ---- 认证态：recovery -------------------------------------------------------

#[tokio::test]
async fn recovery_code_requires_factor_when_2fa_enabled() {
    let (app, _state) = test_stack();
    let (_alice, token) = signup(&app, "alice").await;

    // 首次 enroll 2FA：平台面返回 base32 secret。
    let (status, body) = send(
        &app,
        "POST",
        "/api/2fa/enable",
        Some(json!({})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "2fa enable: {body}");
    let secret = body["secret"].as_str().expect("secret").to_string();

    // 首码确认激活。
    let code = totp_now(&secret);
    let (status, body) = send(
        &app,
        "POST",
        "/api/2fa/confirm",
        Some(json!({"code": code})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "2fa confirm: {body}");

    // 已开 2FA：签发恢复码必须 412（要求当前因子）。
    let (status, body) = send(
        &app,
        "POST",
        "/api/recovery/code",
        Some(json!({})),
        Some(&token),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::PRECONDITION_REQUIRED,
        "2FA 账号签发恢复码应 412：{body}"
    );
}

#[tokio::test]
async fn recovery_reset_wrong_code_records_failure_and_correct_code_clears() {
    let (app, state) = test_stack();
    let (_alice_uid, token) = signup(&app, "alice").await;

    // 2FA 未开：签发一次性恢复码。
    let (status, body) = send(
        &app,
        "POST",
        "/api/recovery/code",
        Some(json!({})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "issue recovery code: {body}");
    let good_code = body["recovery_code"]
        .as_str()
        .expect("recovery_code")
        .to_string();

    // 错误恢复码：进入失败计数臂，返回 4xx（不是路由 404）。
    let (status, body) = send(
        &app,
        "POST",
        "/api/recovery/reset",
        Some(json!({
            "name": "alice",
            "recovery_code": "0000-0000-0000-0000",
            "new_password": "new-password-123",
        })),
        None,
    )
    .await;
    assert!(
        status.is_client_error(),
        "错误恢复码应 4xx：{status} {body}"
    );

    let now = wxlike_core::types::now_ms();
    let risk_key = "recovery:alice".to_string();
    assert!(
        state.risk().count(Action::Login, &risk_key, now).unwrap() >= 1,
        "错误恢复码应记一次登录风控失败计数"
    );

    // 正确恢复码：成功清账并 204。
    let (status, body) = send(
        &app,
        "POST",
        "/api/recovery/reset",
        Some(json!({
            "name": "alice",
            "recovery_code": good_code,
            "new_password": "new-password-123",
        })),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "正确恢复码重置应 204：{body}"
    );
    assert_eq!(
        state.risk().count(Action::Login, &risk_key, now).unwrap(),
        0,
        "重置成功应清空 recovery 风控计数"
    );
}
