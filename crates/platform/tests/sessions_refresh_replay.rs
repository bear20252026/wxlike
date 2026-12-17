//! #545 阶段 1：用户面 refresh 重放吊销 access（P1-1）、原子登出阻断宽限补发
//! （P2-1）、轮换单事务一致性（P2-5）的 HTTP 接线回归。
//!
//! 刻意放在独立文件：`g02_sessions.rs` 已 528 行，继续追加会触发 quality-gate
//! 的单文件净增长 ratchet；本文件只放本 PR 新增的安全/事务断言。

mod common;

use axum::http::StatusCode;
use serde_json::json;

use common::{app, call, platform, req};
use wxlike_platform::AccountSessions;

async fn login(app: &axum::Router, name: &str, device_id: &str) -> (String, String, String) {
    let _ = call(
        app,
        req(
            "POST",
            "/api/register",
            Some(json!({ "name": name, "password": "pw" })),
            None,
        ),
    )
    .await;
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/login",
            Some(json!({
                "name": name,
                "password": "pw",
                "device_id": device_id,
                "device_name": "test-device",
            })),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login: {body}");
    (
        body["user_id"].as_str().unwrap().to_string(),
        body["token"].as_str().unwrap().to_string(),
        body["refresh_token"].as_str().unwrap().to_string(),
    )
}

async fn refresh(app: &axum::Router, raw: &str) -> (StatusCode, serde_json::Value) {
    call(
        app,
        req(
            "POST",
            "/api/sessions/refresh",
            Some(json!({ "refresh_token": raw })),
            None,
        ),
    )
    .await
}

async fn me_status(app: &axum::Router, token: &str) -> StatusCode {
    call(app, req("GET", "/api/me", None, Some(token))).await.0
}

/// P1-1：用户面 refresh 重放（宽限用尽）时，最后一次成功补发签发的 access
/// 必须在同一事务里被删除；修复前用户面只走 `into_result` 拒绝，漏删 access。
#[tokio::test]
async fn user_refresh_replay_revokes_the_new_access_session() {
    let state = platform();
    let app = app(state.clone());
    let (_uid, _token0, refresh0) = login(&app, "replay-user", "dev-r1").await;

    // 第一次正常轮换：access1 / refresh1。
    let (status, body1) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::OK, "{body1}");
    let access1 = body1["token"].as_str().unwrap().to_string();
    let refresh1 = body1["refresh_token"].as_str().unwrap().to_string();

    // 首次重放落在 120s 宽限内：补发 access2 / refresh2（响应丢包自愈）。
    let (status, body2) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::OK, "宽限内首次重放应补发: {body2}");
    let access2 = body2["token"].as_str().unwrap().to_string();
    let refresh2 = body2["refresh_token"].as_str().unwrap().to_string();
    assert_ne!(access2, access1);

    // 第二次重放：宽限用尽 → 整条链吊销（P1-1 用户面同事务删 access）。
    let (status, _) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 最后一次宽限补发签发的 access 必须已失效。
    assert!(
        state.lookup_token(&access2).unwrap().is_none(),
        "重放吊销后宽限补发的 access 必须失效"
    );
    assert_eq!(me_status(&app, &access2).await, StatusCode::UNAUTHORIZED);
    // 链上两枚后继 refresh 同被吊销。
    assert_eq!(refresh(&app, &refresh2).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(refresh(&app, &refresh1).await.0, StatusCode::UNAUTHORIZED);
}

/// P2-1：`/api/logout` 原子吊销 refresh 链后，120s 宽限内重放旧 refresh
/// 也不能补发新 access/refresh；正常丢包宽限由下一个用例守住。
#[tokio::test]
async fn logout_revokes_refresh_chain_and_blocks_grace_replay() {
    let state = platform();
    let app = app(state.clone());
    let (_uid, _token0, refresh0) = login(&app, "logout-user", "dev-l1").await;

    // 先正常轮换一次，让 refresh0 成为"已使用"令牌（进入宽限窗口语义）。
    let (status, body) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let access1 = body["token"].as_str().unwrap().to_string();
    let refresh1 = body["refresh_token"].as_str().unwrap().to_string();

    // 登出当前设备：同事务删 sessions + identity_session_meta + refresh 链 + step-up。
    let (status, _) = call(&app, req("POST", "/api/logout", None, Some(&access1))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(me_status(&app, &access1).await, StatusCode::UNAUTHORIZED);

    // 宽限窗口内重放已使用的旧 refresh：登出优先，不得补发任何新令牌。
    let (status, body) = refresh(&app, &refresh0).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "登出后宽限重放必须拒绝: {body}"
    );
    assert!(
        body["token"].is_null() && body["refresh_token"].is_null(),
        "拒绝响应不得下发新 access/refresh: {body}"
    );

    // 轮换后继 refresh 同样被吊销。
    assert_eq!(refresh(&app, &refresh1).await.0, StatusCode::UNAUTHORIZED);
}

/// 回归：access 会话仍存活时，宽限内重放旧 refresh 必须正常补发
/// （P2-1 的存活检查只应拦住"登出/删会话"，不能误伤丢包自愈）。
#[tokio::test]
async fn grace_replay_still_issues_successor_while_access_alive() {
    let state = platform();
    let app = app(state.clone());
    let (_uid, _token0, refresh0) = login(&app, "grace-user", "dev-g1").await;

    let (status, body1) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::OK, "{body1}");
    let access1 = body1["token"].as_str().unwrap().to_string();
    let refresh1 = body1["refresh_token"].as_str().unwrap().to_string();

    // 访问会话存活：宽限内重放旧 refresh 正常补发。
    assert_eq!(me_status(&app, &access1).await, StatusCode::OK);
    let (status, body2) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::OK, "存活会话下宽限补发应成功: {body2}");
    let access2 = body2["token"].as_str().unwrap().to_string();
    let refresh2 = body2["refresh_token"].as_str().unwrap().to_string();
    assert!(!access2.is_empty() && !refresh2.is_empty());
    assert_eq!(me_status(&app, &access2).await, StatusCode::OK);

    // 补发的后继 refresh 可继续轮换，链未被误伤。
    let (status, body3) = refresh(&app, &refresh2).await;
    assert_eq!(status, StatusCode::OK, "宽限后继应可继续轮换: {body3}");
    assert_eq!(
        me_status(&app, &body3["token"].as_str().unwrap()).await,
        StatusCode::OK
    );
    let _ = refresh1;
}

/// P2-5：轮换成功路径上，新 access 签发、sid 挂接、旧 access 清理在同一事务
/// 提交；新 access 立即可用、旧 access 失效、后继 refresh 沿同一 sid 继续。
#[tokio::test]
async fn rotation_commits_new_access_and_sid_atomically() {
    let state = platform();
    let app = app(state.clone());
    let (_uid, token0, refresh0) = login(&app, "atomic-user", "dev-a1").await;

    let (status, body) = refresh(&app, &refresh0).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let access1 = body["token"].as_str().unwrap().to_string();
    let refresh1 = body["refresh_token"].as_str().unwrap().to_string();
    let sid = body["sid"].as_str().unwrap().to_string();
    assert!(!sid.is_empty());

    assert_eq!(me_status(&app, &access1).await, StatusCode::OK);
    assert_eq!(me_status(&app, &token0).await, StatusCode::UNAUTHORIZED);

    let (status, body2) = refresh(&app, &refresh1).await;
    assert_eq!(status, StatusCode::OK, "后继 refresh 应可继续轮换: {body2}");
    assert_eq!(
        body2["sid"].as_str().unwrap(),
        sid,
        "同一设备链 sid 必须保持"
    );
    assert_eq!(
        me_status(&app, &body2["token"].as_str().unwrap()).await,
        StatusCode::OK
    );
}
