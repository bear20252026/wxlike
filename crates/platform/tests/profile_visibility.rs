//! S-01/IR-071 profile 可见性契约测试（独立测试目标，避免 `api.rs` 巨石化）。
//!
//! 覆盖：
//! * 自己看自己含 `signature`；已登录无关系他人仅 `{user_id,name,avatar}`；
//! * 匿名按 id 枚举被统一拒绝，existing / nonexistent / 伪造 token 响应逐字一致；
//! * 匿名未知 id 统一 401（不泄露存在性），登录后未知 id 404，穿越形 id 4xx。
//!
//! 走真实 axum router + `tower::oneshot`，不 mock 传输层。

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_platform::{Platform, PlatformOptions};

fn app() -> Router {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        ..Default::default()
    };
    Platform::router(Platform::in_memory_with(opts).unwrap().shared())
}

async fn call(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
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

async fn register(app: &Router, name: &str) -> (String, String) {
    let (status, body) = call(
        app.clone(),
        req(
            "POST",
            "/api/register",
            Some(json!({"name": name, "password": "pw"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "register {name}: {body}");
    (
        body["user_id"].as_str().unwrap().to_string(),
        body["token"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn profile_write_then_read() {
    let app = app();
    let (uid, token) = register(&app, "erin").await;
    let (status, _) = call(
        app.clone(),
        req(
            "PUT",
            "/api/profile",
            Some(json!({"avatar": "a.png", "signature": "hello world", "name": "Erin2"})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, me) = call(app.clone(), req("GET", "/api/me", None, Some(&token))).await;
    assert_eq!(me["avatar"].as_str().unwrap(), "a.png");
    assert_eq!(me["signature"].as_str().unwrap(), "hello world");
    assert_eq!(me["name"].as_str().unwrap(), "Erin2");

    // partial patch leaves other fields alone
    let (status, _) = call(
        app.clone(),
        req(
            "PUT",
            "/api/profile",
            Some(json!({"signature": "later"})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, me) = call(app.clone(), req("GET", "/api/me", None, Some(&token))).await;
    assert_eq!(me["avatar"].as_str().unwrap(), "a.png");
    assert_eq!(me["signature"].as_str().unwrap(), "later");

    // 自己看自己：完整字段（含 signature）。
    let (status, selfp) = call(
        app.clone(),
        req("GET", &format!("/api/profile/{uid}"), None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(selfp["name"].as_str().unwrap(), "Erin2");
    assert_eq!(selfp["avatar"].as_str().unwrap(), "a.png");
    assert_eq!(selfp["signature"].as_str().unwrap(), "later");

    // 另一个已登录但无好友/同群关系的用户：最小公开集，signature 不外露。
    let (_bob_uid, bob_token) = register(&app, "bob").await;
    let (status, other) = call(
        app.clone(),
        req(
            "GET",
            &format!("/api/profile/{uid}"),
            None,
            Some(&bob_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(other["name"].as_str().unwrap(), "Erin2");
    assert_eq!(other["avatar"].as_str().unwrap(), "a.png");
    assert!(other.get("signature").is_none(), "signature 仅本人可见");

    // 匿名：统一 401，不返回任何资料字段（S-01 反枚举）。
    let (status, anon) = call(
        app.clone(),
        req("GET", &format!("/api/profile/{uid}"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(anon.get("name").is_none() && anon.get("avatar").is_none());
}

/// S-01/IR-071 负向测试：匿名按 id 枚举 profile 必须被统一拒绝，
/// 且 existing / nonexistent / 伪造 token 的响应完全不可区分（不泄露存在性）。
#[tokio::test]
async fn anonymous_profile_enumeration_is_uniform() {
    let app = app();
    let (uid, _token) = register(&app, "erin").await;
    let existing = format!("/api/profile/{uid}");
    let missing = "/api/profile/ffffffffffffffff";

    let (s1, b1) = call(app.clone(), req("GET", &existing, None, None)).await;
    let (s2, b2) = call(app.clone(), req("GET", missing, None, None)).await;
    assert_eq!(s1, StatusCode::UNAUTHORIZED);
    assert_eq!(s2, StatusCode::UNAUTHORIZED);
    // 状态码 + 响应体逐字一致：匿名无法区分目标是否存在。
    assert_eq!(b1, b2, "existing/nonexistent 匿名响应必须不可区分");
    assert_eq!(b1["code"].as_str(), Some("unauthorized"));
    assert!(b1.get("name").is_none() && b1.get("avatar").is_none());

    // 伪造/过期 token 同样按匿名处理，拿到同一个 401 响应。
    let (s3, b3) = call(app.clone(), req("GET", &existing, None, Some("deadbeef"))).await;
    assert_eq!(s3, StatusCode::UNAUTHORIZED);
    assert_eq!(b3, b1);
}

#[tokio::test]
async fn public_profile_unknown_id_is_404() {
    let app = app();
    let (_, token) = register(&app, "carol").await;
    // 匿名访问不存在的 id：与存在的 id 一样在权限层统一 401（不泄露存在性）。
    let (status, _) = call(
        app.clone(),
        req("GET", "/api/profile/ffffffffffffffff", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // 已登录访问不存在的 id：404。
    let (status, _) = call(
        app.clone(),
        req("GET", "/api/profile/ffffffffffffffff", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // traversal-shaped id is refused, no filesystem/SQL reach
    let (status, _) = call(
        app.clone(),
        req("GET", "/api/profile/../../etc", None, None),
    )
    .await;
    assert!(status.is_client_error(), "got {status}");
}
