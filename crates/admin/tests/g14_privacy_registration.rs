//! G14 第 3 轮收尾的 handler 级测试：
//! 1. 隐私请求列表真分页（`page.{total,rows,limit,offset}` + 兼容 `requests`）与
//!    非法分页 400 `PAGINATION_INVALID`；
//! 2. 终端用户令牌打管理 API → 401 `AUDIENCE_MISMATCH`（在既有 gate 内）；
//! 3. `GET /api/admin/registration` 自省：未登记 200 `available:false`，显式 id 后
//!    `available:true`（不伪造登记、不改 G00 文件）。

#![allow(dead_code)]

#[path = "common/mod.rs"]
mod common;
#[path = "g14_common/mod.rs"]
mod g14;

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_admin::{AccountStore, App, PlatformRead};

use common::TempDir;

/// 用 common harness 装配一个只读 App，并可覆盖 registration id。
async fn app_with_registration(tag: &str, registration_id: Option<String>) -> (TempDir, Arc<App>) {
    let dir = TempDir::create(tag);
    let platform_db = dir.join("wxlike.db");
    let _ = common::platform(&platform_db);
    let accounts_db = dir.join("adminx.db");
    let read = PlatformRead::open(&platform_db).expect("只读打开平台库");
    let accounts = AccountStore::open(&accounts_db).await.unwrap();
    let mut cfg = common::cfg(platform_db, accounts_db, "http://127.0.0.1:1".into());
    cfg.registration_id = registration_id;
    let app = App::assemble(read, accounts, cfg)
        .await
        .expect("装配 adminx");
    (dir, app)
}

#[tokio::test]
async fn privacy_requests_are_paginated_with_compat_requests_field() {
    let mut env = g14::Env::new("g14-priv-page").await;
    let root = env.ready("root").await;

    // 全新 adminx 库：造 3 条隐私请求（root 有 ExportPii 权限且已 step-up）。
    for i in 0..3 {
        let (status, body) = env
            .call(
                "POST",
                "/api/g14/privacy/requests",
                Some(&root),
                Some(json!({
                    "user_id": format!("u_page_{i}"),
                    "kind": "export",
                    "reason": "分页测试"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "造数失败: {body}");
    }

    // 第 1 页：limit=2 offset=0。
    let (status, body) = env
        .call(
            "GET",
            "/api/g14/privacy/requests?limit=2&offset=0",
            Some(&root),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["page"]["limit"], 2);
    assert_eq!(body["page"]["offset"], 0);
    assert_eq!(body["page"]["total"].as_i64().unwrap(), 3);
    assert_eq!(body["page"]["rows"].as_array().unwrap().len(), 2);
    // 兼容旧前端的顶层 requests 字段：等于本页 rows（不是全量）。
    assert_eq!(body["requests"].as_array().unwrap().len(), 2);
    assert_eq!(
        body["requests"][0]["id"], body["page"]["rows"][0]["id"],
        "requests 必须与 page.rows 同源同序"
    );

    // 第 2 页：offset=2，只剩 1 条。
    let (status, page2) = env
        .call(
            "GET",
            "/api/g14/privacy/requests?limit=2&offset=2",
            Some(&root),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page2}");
    assert_eq!(page2["page"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(page2["page"]["total"].as_i64().unwrap(), 3);

    // 非法分页：负数 / 超上限 / 不可解析 → 400 PAGINATION_INVALID。
    for q in ["limit=101", "limit=-1", "limit=0", "offset=-1", "limit=abc"] {
        let (status, body) = env
            .call(
                "GET",
                &format!("/api/g14/privacy/requests?{q}"),
                Some(&root),
                None,
            )
            .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{q} 应 400，实际 {status}: {body}"
        );
        assert_eq!(body["code"], "PAGINATION_INVALID", "{q} -> {body}");
    }
}

#[tokio::test]
async fn end_user_token_is_rejected_with_audience_mismatch_code() {
    let env = g14::Env::new("g14-audience").await;
    // wxu_ 前缀被识别为终端用户凭据；门内（非另起中间件）直接 401 AUDIENCE_MISMATCH。
    let (status, body) = env
        .call("GET", "/api/g14/audit", Some("wxu_deadbeef"), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["code"], "AUDIENCE_MISMATCH", "{body}");
    assert!(
        body["error"].as_str().unwrap_or("").contains("admin"),
        "拒绝消息应带期望 audience: {body}"
    );
}

#[tokio::test]
async fn registration_introspection_reports_pending_then_registered() {
    // 未提供 registration id：200 + available:false + 原因 + 描述符。
    let (_dir1, app1) = app_with_registration("g14-reg-pending", None).await;
    let (status, body) = common::call(
        &app1.router(),
        common::req("GET", "/api/admin/registration", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], false);
    assert_eq!(body["reason"], "G00_REGISTRATION_PENDING");
    assert_eq!(body["service"], "adminx");
    assert_eq!(body["audience"], "admin");
    assert!(body["version"].as_str().unwrap_or("").contains('.'));
    assert!(
        body["descriptor"]["routes"].as_array().unwrap().len() >= 3,
        "描述符应列出路由摘要: {body}"
    );
    assert!(
        !body["descriptor"]["requires"]
            .as_array()
            .unwrap()
            .is_empty(),
        "描述符应列出依赖: {body}"
    );

    // 显式提供 id（模拟 G00 登记后由运维回填）：available:true + id，不伪造其它字段。
    let (_dir2, app2) = app_with_registration("g14-reg-ok", Some("reg-g00-123".to_string())).await;
    let (status, body) = common::call(
        &app2.router(),
        common::req("GET", "/api/admin/registration", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true);
    assert_eq!(body["registration_id"], "reg-g00-123");
    assert_eq!(body["descriptor"]["service"], "adminx");
    assert_eq!(body["descriptor"]["audience"], "admin");
}

#[tokio::test]
async fn registration_endpoint_is_public_but_other_admin_api_still_gated() {
    let (_dir, app) = app_with_registration("g14-reg-public", None).await;
    // 自省端点公开（无令牌可达）。
    let (status, _) = common::call(
        &app.router(),
        common::req("GET", "/api/admin/registration", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 同前缀的其它 /api/admin 路径没有被一并放行：未带凭据仍 401（门默认拒绝）。
    let (status, body) = common::call(
        &app.router(),
        common::req("GET", "/api/admin/other-secret", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
}
