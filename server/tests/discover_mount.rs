//! #571 方向 3 阶段 1：`discover_mount` 单一入口合并后的双域路由验收。
//!
//! 合并前服务目录（原 `discover_mount.rs`，`crates/service-catalog`）在 server
//! 层没有集成测试；发现域（原 `discovery_mount.rs`）由 `server/tests/discovery_mount.rs`
//! 覆盖。本文件钉住合并后**同一入口**仍同时挂载两个域，且服务目录面的关键响应
//! 与合并前一致：
//! 1. 服务目录面：匿名 401（不是 404 —— 404 说明路由没挂上）；登录后默认空目录
//!    诚实返回 `{"items":[]}`，订单列表 `{"items":[]}`，不塞静态假数据；
//! 2. 报价路由穿过鉴权与路由后，在空目录下如实 404（`service not found`），
//!    证明请求到达了域 handler，而非漏挂或被鉴权挡在外面；
//! 3. 合并入口共存：发现域 `POST /api/v1/scan` 匿名仍 401，服务目录
//!    `GET /api/services` 匿名仍 401 —— 丢掉任一域 router 即红。

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_server::{start_stack, StackOptions};

async fn boot() -> wxlike_server::Stack {
    start_stack(StackOptions::test_in_memory()).await.unwrap()
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, body)
}

fn request(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    match body {
        Some(value) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

/// 真注册：走平台 `/api/register`，token 来自 `sessions` 表。
async fn register(app: &Router, name: &str) -> String {
    let (status, reply) = send(
        app,
        request(
            "POST",
            "/api/register",
            None,
            Some(json!({"name": name, "password": "pw"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "register {name}: {reply}");
    reply["token"].as_str().unwrap().to_string()
}

/// 服务目录面：鉴权唯一一条路 + 默认空目录/空订单的诚实投影。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn catalog_surface_requires_auth_and_reports_empty_catalog() {
    let stack = boot().await;
    let app = stack.app.clone();

    // 匿名访问目录/订单/报价都必须 401；若合并丢掉 catalog router，会变成 404。
    for (method, uri) in [
        ("GET", "/api/services"),
        ("GET", "/api/orders"),
        ("GET", "/api/quotes?service_id=demo"),
    ] {
        let (status, body) = send(&app, request(method, uri, None, None)).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {uri} 匿名应 401（路由须挂载且鉴权）: {body}"
        );
    }

    let token = register(&app, "rfc571-d3-catalog").await;

    // 默认空目录：200 且 items 为空数组，不拿静态假数据冒充目录。
    let (status, body) = send(&app, request("GET", "/api/services", Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "services: {body}");
    assert_eq!(body["items"], json!([]), "默认目录应为空数组: {body}");

    // 订单列表：200 且 items 为空数组。
    let (status, body) = send(&app, request("GET", "/api/orders", Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "orders: {body}");
    assert_eq!(body["items"], json!([]), "默认无订单: {body}");

    // 报价路由已挂载且鉴权通过：空目录下未知服务由域内如实报 404
    // （service not found），区别于"路由漏挂"的 404 与"未鉴权"的 401。
    let (status, body) = send(
        &app,
        request("GET", "/api/quotes?service_id=demo", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "空目录报价应 404: {body}");
    assert!(
        body["error"].as_str().is_some_and(|msg| !msg.is_empty()),
        "错误体应带非空 error 文案: {body}"
    );

    stack.shutdown(Duration::from_secs(2)).await;
}

/// 合并入口共存：同一 `Stack::app` 上发现域与服务目录域都仍在。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn merged_entry_mounts_both_discover_and_discovery() {
    let stack = boot().await;
    let app = stack.app.clone();

    // 发现域（扫码）：匿名 401 而非 404，证明 discovery router 未在合并中丢失。
    let (status, body) = send(&app, request("POST", "/api/v1/scan", None, None)).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "发现域 /api/v1/scan 必须仍挂载并鉴权: {body}"
    );

    // 服务目录域：匿名 401 而非 404，证明 catalog router 仍在同一入口。
    let (status, body) = send(&app, request("GET", "/api/services", None, None)).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "服务目录 /api/services 必须仍挂载: {body}"
    );

    stack.shutdown(Duration::from_secs(2)).await;
}
