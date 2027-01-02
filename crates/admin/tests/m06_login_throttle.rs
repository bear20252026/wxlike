//! M-06：管理端登录的失败退避、留痕与来源地址。
//!
//! 三条要证明的事：
//! 1. 连续错口令会被退避挡下（不是"返回 401 就算完"，要真的 429 且正确口令也进不来）；
//! 2. 成功一次会清零——合法用户不背着别人的失败继续被拖；
//! 3. 来源地址不采信 body 自报的 `ip`：换着花的 `ip` 也绕不过按账号的退避，
//!    且留痕里的 ip 只来自连接/可信反代。

mod common;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_admin::auth::Role;

use common::{call, live, req, PW};

async fn login_once(
    app: &std::sync::Arc<wxlike_admin::App>,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    call(&app.router(), req("POST", "/api/login", Some(body), None)).await
}

#[tokio::test]
async fn repeated_bad_passwords_are_throttled_and_audited() {
    let (_dir, _p, app, _base) = live("m06-throttle").await;
    app.accounts().add("ops", PW, Role::Viewer).await.unwrap();

    // 前 5 次自由失败：401，且账号存在与否同样对待
    for i in 0..5 {
        let (status, _) = login_once(
            &app,
            json!({"username": "ops", "password": "wrong-password", "ip": format!("10.0.0.{i}")}),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "attempt {i}");
    }
    // 第 6 次：退避生效，429，消息里带还要等多久
    let (status, body) = login_once(
        &app,
        json!({"username": "ops", "password": "wrong-password"}),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    let msg = body["error"].as_str().unwrap_or_default();
    assert!(msg.contains("秒"), "要告诉运维多久后重试: {msg}");

    // 退避期内连正确口令也被挡——否则退避毫无意义
    let (status, _) = login_once(&app, json!({"username": "ops", "password": PW})).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    // 留痕：至少 5 条 bad_password + 1 条 blocked，且 ip 不是 body 里那个
    let rows = app.accounts().recent_login_attempts(20).await.unwrap();
    let bad = rows.iter().filter(|r| r.2 == "bad_password").count();
    let blocked = rows.iter().filter(|r| r.2 == "blocked").count();
    assert_eq!(bad, 5, "{rows:?}");
    assert_eq!(blocked, 2, "退避挡下的两次也要留痕: {rows:?}");
    assert!(
        rows.iter().all(|r| !r.1.starts_with("10.0.0.")),
        "body 里自报的 ip 不能进留痕: {rows:?}"
    );
}

#[tokio::test]
async fn a_successful_login_resets_the_counter() {
    let (_dir, _p, app, _base) = live("m06-reset").await;
    app.accounts().add("ops2", PW, Role::Viewer).await.unwrap();

    for _ in 0..3 {
        let (status, _) = login_once(&app, json!({"username": "ops2", "password": "nope"})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, _) = login_once(&app, json!({"username": "ops2", "password": PW})).await;
    assert_eq!(status, StatusCode::OK, "失败 3 次后仍应能正常登录");

    // 清零后重新计数：再失败 5 次还是 401，第 6 次才 429
    for i in 0..5 {
        let (status, _) = login_once(&app, json!({"username": "ops2", "password": "nope"})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "after reset {i}");
    }
    let (status, _) = login_once(&app, json!({"username": "ops2", "password": "nope"})).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn throttling_is_per_account() {
    let (_dir, _p, app, _base) = live("m06-per-account").await;
    app.accounts()
        .add("locked", PW, Role::Viewer)
        .await
        .unwrap();
    app.accounts()
        .add("innocent", PW, Role::Viewer)
        .await
        .unwrap();

    for _ in 0..6 {
        let _ = login_once(&app, json!({"username": "locked", "password": "nope"})).await;
    }
    let (status, _) = login_once(&app, json!({"username": "locked", "password": PW})).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    // 别的账号不受牵连
    let (status, _) = login_once(&app, json!({"username": "innocent", "password": PW})).await;
    assert_eq!(status, StatusCode::OK);
}
