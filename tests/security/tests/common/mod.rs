//! `tests/security` 的共用夹具。
//!
//! 原则：**只搭真实路由**（`Platform::router` + #684 3B-2f 迁入 server 的
//! `relations_mount::assemble`），不打桩。多账号用 `signup` 真注册，越权用例
//! 就是"用 B 的 token 打 A 的对象"——这正是线上会发生的动作。需要控制时间的
//! 部分（风控窗口）用引擎的 `now_ms` 入参，不 sleep。
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_platform::{Platform, PlatformOptions, PlatformState};

/// 管理端令牌：与 `PlatformOptions.admin_token` 一致，供"管理面必须真的要求
/// 管理令牌"的用例使用。
pub const ADMIN_TOKEN: &str = "security-test-admin";

pub fn platform() -> PlatformState {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        admin_token: Some(ADMIN_TOKEN.to_string()),
        ..Default::default()
    };
    Platform::in_memory_with(opts).unwrap().shared()
}

pub fn app(state: PlatformState) -> Router {
    // #684 3B-2f：关系域（friends/groups/groups_admin/relations）已迁到 server
    // relations_mount；把它 merge 回安全测试栈，保证 /api/friends、/api/groups*、
    // blocks/陌生人/可见性等越权断言打到真实路由而非 404。
    let (relations, _relations_service) = wxlike_server::relations_mount::assemble(&state);
    Platform::router(state).merge(relations)
}

pub fn req(method: &str, path: &str, body: Option<Value>, token: Option<&str>) -> Request<Body> {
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

/// 同一个请求，额外带自定义头（幂等键、管理令牌）。
pub fn req_with_headers(
    method: &str,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
    extra: &[(&str, &str)],
) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    b.body(match body {
        Some(v) => Body::from(v.to_string()),
        None => Body::empty(),
    })
    .unwrap()
}

pub async fn call(app: &Router, r: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(r).await.unwrap();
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

pub async fn signup(app: &Router, name: &str) -> (String, String) {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/register",
            Some(json!({"name": name, "password": "pw-123456"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "signup {name}: {body}");
    (
        body["user_id"].as_str().unwrap().to_string(),
        body["token"].as_str().unwrap().to_string(),
    )
}

/// 建群并返回 group_id。群主是 `owner_token` 对应的人。
pub async fn create_group(app: &Router, token: &str, name: &str) -> String {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": name})),
            Some(token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create group: {body}");
    body["group_id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .unwrap_or_else(|| panic!("create group 没返回 id: {body}"))
        .to_string()
}

/// 断言"这个响应没有把对象给出去"：越权的正确形状是 401/403/404，
/// 而不是 200 + 数据，也不是 500（500 说明校验抛错而不是拒绝）。
pub fn assert_denied(status: StatusCode, body: &Value, what: &str) {
    assert!(
        matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "{what} 应当被拒绝（401/403/404），实际 {status} body={body}"
    );
}
