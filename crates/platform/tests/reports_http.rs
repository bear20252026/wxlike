//! 用户举报 HTTP 面 + 嵌入式 admin 管理直调面契约。
//!
//! 状态机本身（`wxlike_report`）和库层方法（`ReportDesk::*`）已有测试，但接口层
//! 容易出的错是：**越权可见**（别人的工单出现在我的列表里）、**错误码不对**
//! （非法流转给 500 而不是 409），以及**管理路由重新漏挂到公网**。
//!
//! 公网只保留 `/api/reports` 的提交/自查；`/api/admin/reports*` 已退役，管理端
//! 举报处置经嵌入式 admin 进程内 `ReportDesk` 直调。

mod common;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_platform::{Platform, PlatformOptions, ReportDesk};
use wxlike_report::{Action, State};

const ADMIN_TOKEN: &str = "s3cret";

fn platform_with_admin() -> Platform {
    Platform::in_memory_with(PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        admin_token: Some(ADMIN_TOKEN.into()),
        ..Default::default()
    })
    .unwrap()
}

async fn report_as(app: &axum::Router, token: &str, target: &str) -> String {
    let (status, body) = common::call(
        app,
        common::req(
            "POST",
            "/api/reports",
            Some(json!({
                "target_kind": "user",
                "target_id": target,
                "reason": "spam",
                "detail": "一直刷屏"
            })),
            Some(token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"], "open");
    body["ticket_id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_report_is_visible_only_to_its_reporter() {
    let p = platform_with_admin().shared();
    let app = Platform::router(p.clone());
    let (_alice, alice) = common::signup(&app, "alice").await;
    let (bob_id, bob) = common::signup(&app, "bob").await;

    let id = report_as(&app, &alice, &bob_id).await;

    let (status, body) =
        common::call(&app, common::req("GET", "/api/reports", None, Some(&alice))).await;
    assert_eq!(status, StatusCode::OK);
    let rows = body["tickets"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], id.as_str());

    // bob 不是举报人，看不到这条
    let (_, body) = common::call(&app, common::req("GET", "/api/reports", None, Some(&bob))).await;
    assert!(
        body["tickets"]
            .as_array()
            .map(Vec::is_empty)
            .unwrap_or(false),
        "别人的工单不该出现在我的列表里：{body}"
    );
}

#[tokio::test]
async fn public_admin_report_routes_are_retired() {
    let p = platform_with_admin().shared();
    let app = Platform::router(p.clone());
    let (_alice, alice) = common::signup(&app, "alice").await;
    let (bob_id, _bob) = common::signup(&app, "bob").await;
    report_as(&app, &alice, &bob_id).await;

    // 旧 `/api/admin/reports*` 不得再出现在公网 router：无论带不带管理令牌都 404。
    for token in [None, Some(ADMIN_TOKEN), Some("wrong")] {
        for (method, path) in [
            ("GET", "/api/admin/reports".to_string()),
            ("POST", "/api/admin/reports/t-1/triage".to_string()),
            ("POST", "/api/admin/reports/t-1/act".to_string()),
            ("POST", "/api/admin/reports/t-1/close".to_string()),
            ("POST", "/api/admin/reports/t-1/reject".to_string()),
        ] {
            let r = common::req(method, &path, Some(json!({"note": "x"})), None);
            let mut r = r;
            if let Some(t) = token {
                r.headers_mut().insert("x-admin-token", t.parse().unwrap());
            }
            let (status, body) = common::call(&app, r).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "{method} {path} token={token:?} 必须 404，实际：{body}"
            );
        }
    }

    // 用户侧路由仍保留；管理端通过进程内 `ReportDesk` 读取队列。
    let queue = p.report_queue(Some("open"), 50).await.unwrap();
    assert_eq!(queue.len(), 1);
    let (status, _) =
        common::call(&app, common::req("GET", "/api/reports", None, Some(&alice))).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn lifecycle_direct_moves_through_every_state() {
    let p = platform_with_admin().shared();
    let app = Platform::router(p.clone());
    let (_alice, alice) = common::signup(&app, "alice").await;
    let (bob_id, _bob) = common::signup(&app, "bob").await;
    let id = report_as(&app, &alice, &bob_id).await;

    // 分诊
    let ticket = p.triage_report(&id, "mod-alice", "受理").await.unwrap();
    assert_eq!(ticket.state, State::Triaged);
    assert_eq!(
        ticket.handler.as_deref(),
        Some("mod-alice"),
        "审计要记到具体人"
    );

    // 处置
    let ticket = p
        .act_on_report(&id, "mod-alice", Action::Warn, "警告一次")
        .await
        .unwrap();
    assert_eq!(ticket.state, State::Actioned);

    // 关闭
    let ticket = p
        .close_report(&id, "mod-alice", "已通知举报人")
        .await
        .unwrap();
    assert_eq!(ticket.state, State::Closed);
    assert_eq!(ticket.history.len(), 3);

    // 终态之后不能再改判：稳定 4xx。
    let err = p
        .reject_report(&id, "mod-alice", "改判")
        .await
        .expect_err("终态后的非法流转必须是错误");
    assert!(
        err.status().is_client_error(),
        "终态后的非法流转必须是 4xx（客户端要能区分「操作错了」与「服务炸了」），拿到 {}: {err:?}",
        err.status()
    );

    // 队列里已经没有它了
    let queue = p.report_queue(None, 50).await.unwrap();
    assert!(queue.is_empty(), "{queue:?}");
}

#[tokio::test]
async fn acting_before_triage_is_a_client_error_not_a_500() {
    let p = platform_with_admin().shared();
    let app = Platform::router(p.clone());
    let (_alice, alice) = common::signup(&app, "alice").await;
    let (bob_id, _bob) = common::signup(&app, "bob").await;
    let id = report_as(&app, &alice, &bob_id).await;

    let err = p
        .act_on_report(&id, "mod-alice", Action::Ban, "跳过分诊")
        .await
        .expect_err("未分诊直接处置应当失败");
    assert!(
        err.status().is_client_error(),
        "未分诊直接处置应当是 4xx，实际 {}: {err:?}",
        err.status()
    );
}

#[tokio::test]
async fn unknown_reason_is_422() {
    let p = platform_with_admin().shared();
    let app = Platform::router(p.clone());
    let (_alice, alice) = common::signup(&app, "alice").await;
    let (bob_id, _bob) = common::signup(&app, "bob").await;

    let (status, body) = common::call(
        &app,
        common::req(
            "POST",
            "/api/reports",
            Some(json!({
                "target_kind": "user",
                "target_id": bob_id,
                "reason": "i-just-dont-like-it",
                "detail": ""
            })),
            Some(&alice),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}
