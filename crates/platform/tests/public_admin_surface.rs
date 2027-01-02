//! R1 返工回归：公网 `Platform::router` 不再暴露任何 `/api/admin/*` 管理路由。
//!
//! 管理处置只存在于嵌入式 admin 的进程内 `AdminOpsDesk` / `ReportDesk` /
//! `ModerationDesk` 直调面；这里验证所有已退役的 identity / moderation /
//! reports 管理路径在匿名、普通用户、错误令牌、静态管理令牌与真实 Admin
//! 会话令牌下都返回 404，同时保留 `/api/reports`、`/api/moderation/check`
//! 用户路由。

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_identity::{session, Audience};
use wxlike_platform::{Platform, PlatformOptions};

fn file_platform() -> (Router, String) {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-public-admin-retired-{}-{}",
        std::process::id(),
        wxlike_platform::random_hex(6)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("wxlike.db").to_str().unwrap().to_string();
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        admin_token: Some("static-admin-token".to_string()),
        ..Default::default()
    };
    let platform = Platform::open_with(Some(&path), opts).unwrap();
    (Platform::router(platform.shared()), path)
}

async fn call(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, body)
}

fn req(method: &str, path: &str, body: Option<Value>, token: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    b.body(match body {
        Some(v) => Body::from(v.to_string()),
        None => Body::empty(),
    })
    .unwrap()
}

async fn register_and_login(app: &Router, name: &str) -> (String, String) {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/register",
            Some(json!({"name": name, "password": "pw"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "register {name}: {body}");
    let user_id = body["user_id"].as_str().unwrap().to_string();
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/login",
            Some(json!({"name": name, "password": "pw"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login {name}: {body}");
    (user_id, body["token"].as_str().unwrap().to_string())
}

async fn admin_session(path: &str, user_id: &str) -> String {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA busy_timeout = 5000;").unwrap();
    let reg = wxlike_identity::device::Registration {
        platform: "desktop".to_string(),
        label: "管理端".to_string(),
        os_version: "linux".to_string(),
        app_version: "1.0.0".to_string(),
        identity_key: "key-public-admin-retired".to_string(),
    };
    wxlike_identity::device::register_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        user_id,
        "device-public-admin-retired",
        &reg,
        wxlike_core::types::now_ms() as i64,
    )
    .await
    .unwrap();
    session::open(
        &conn,
        user_id,
        "device-public-admin-retired",
        Audience::Admin,
        60_000,
        "127.0.0.1",
        wxlike_core::types::now_ms() as i64,
    )
    .await
    .unwrap()
    .access_token
}

#[tokio::test]
async fn every_legacy_public_admin_route_is_404_and_user_routes_remain() {
    let (app, path) = file_platform();
    let (_victim_id, victim_token) = register_and_login(&app, "public-admin-victim").await;
    let (operator_id, _operator_token) = register_and_login(&app, "public-admin-operator").await;
    let admin_token = admin_session(&path, &operator_id).await;

    let retired: &[(&str, &str)] = &[
        ("POST", "/api/admin/identity/users/u1/suspend"),
        ("POST", "/api/admin/identity/users/u1/unsuspend"),
        ("POST", "/api/admin/identity/devices/d1/revoke"),
        ("POST", "/api/admin/identity/groups/g1/govern"),
        ("POST", "/api/admin/identity/users/u1/privacy/delete"),
        ("GET", "/api/admin/identity/users/u1/privacy/jobs/j1"),
        (
            "GET",
            "/api/admin/identity/users/u1/privacy/jobs/j1/artifact",
        ),
        ("GET", "/api/admin/identity/users/u1"),
        ("GET", "/api/admin/identity/devices/d1"),
        ("GET", "/api/admin/identity/groups/g1"),
        ("GET", "/api/admin/moderation/queue"),
        ("POST", "/api/admin/moderation/m1/release"),
        ("POST", "/api/admin/moderation/m1/reject"),
        ("PUT", "/api/admin/moderation/mode"),
        ("GET", "/api/admin/reports"),
        ("POST", "/api/admin/reports/r1/triage"),
        ("POST", "/api/admin/reports/r1/act"),
        ("POST", "/api/admin/reports/r1/close"),
        ("POST", "/api/admin/reports/r1/reject"),
    ];

    for (method, route) in retired {
        let attempts: &[(&str, Option<&str>, Option<&str>)] = &[
            ("匿名", None, None),
            ("普通用户 bearer", Some(&victim_token), None),
            ("错误 x-admin-token", None, Some("wrong-admin")),
            ("静态平台 admin_token", None, Some("static-admin-token")),
            (
                "真实 Admin 会话令牌",
                Some(&admin_token),
                Some(&admin_token),
            ),
        ];
        for (label, bearer, admin) in attempts {
            let mut request = req(method, route, Some(json!({})), *bearer);
            if let Some(t) = admin {
                request
                    .headers_mut()
                    .insert("x-admin-token", t.parse().expect("header value"));
            }
            let (status, body) = call(&app, request).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "{method} {route}（{label}）必须 404，实际 {status} {body}"
            );
        }
    }

    // 用户路由未被误删：举报自查/审核检查仍可经真实用户会话访问。
    let (status, _) = call(&app, req("GET", "/api/reports", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "匿名 /api/reports 应 401");
    let (status, body) = call(&app, req("GET", "/api/reports", None, Some(&victim_token))).await;
    assert_eq!(status, StatusCode::OK, "/api/reports 应保留: {body}");
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/moderation/check",
            Some(json!({"text": "hello"})),
            Some(&victim_token),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "/api/moderation/check 应保留: {body}"
    );
}
