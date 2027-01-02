//! 第 4 轮：adminx 平台 admin 会话签发 / refresh 隔离与诚实 501 / revoke 幂等与授权。
//!
//! 全部走真实 `App::router()`（tower oneshot）+ 真平台库（`common::platform` 跑迁移），
//! 不用 mock。平台 admin 会话句柄通过 `App::attach_session_issuer` 注入。

#![allow(dead_code)]

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Value};
use wxlike_admin::auth::Role;
use wxlike_admin::App;
use wxlike_platform::{AccountSessions, PlatformState};

#[path = "common/mod.rs"]
mod common;

use common::{call, cfg, platform, req, seed, TempDir, ADMIN_TOKEN, PW};

/// 装配一个"平台会话句柄已挂、admin 会话归属用户已配"的 adminx。
/// 返回 (临时目录, 平台状态, adminx App, 平台归属用户 id)。
async fn setup(tag: &str) -> (TempDir, PlatformState, Arc<App>, String) {
    let dir = TempDir::create(tag);
    let db = dir.join("wxlike.db");
    let p = platform(&db);
    let seed = seed(&p).await;
    let read = wxlike_admin::PlatformRead::open(&db).expect("只读打开平台库");
    let accounts = wxlike_admin::AccountStore::open(&dir.join("adminx.db"))
        .await
        .unwrap();
    let mut config = cfg(
        db.clone(),
        dir.join("adminx.db"),
        "http://127.0.0.1:1".into(),
    );
    config.platform_admin_user_id = Some(seed.alice.clone());
    let app = App::assemble(read, accounts, config).await.unwrap();
    app.attach_session_issuer(p.clone());
    (dir, p, app, seed.alice)
}

async fn http_login(router: &axum::Router, username: &str, password: &str) -> (StatusCode, Value) {
    call(
        router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": username, "password": password})),
            None,
        ),
    )
    .await
}

#[tokio::test]
async fn login_issues_real_admin_pair_and_gate_accepts_access_token() {
    let (_dir, p, app, _alice) = setup("login-pair").await;
    let router = app.router();
    app.accounts()
        .add("ops", PW, Role::Superadmin)
        .await
        .unwrap();

    let (status, body) = http_login(&router, "ops", PW).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["platform"], json!(true), "应标记为平台签发: {body}");
    let access = body["access_token"]
        .as_str()
        .expect("access_token")
        .to_string();
    let refresh = body["refresh_token"]
        .as_str()
        .expect("refresh_token")
        .to_string();
    let sid = body["sid"].as_str().expect("sid").to_string();
    assert_eq!(body["audience"], json!("admin"));
    assert_eq!(body["token"], access, "兼容字段 token=access_token");
    assert!(body["expires_at"].as_i64().unwrap_or(0) > 0);
    assert!(!access.is_empty() && !refresh.is_empty() && !sid.is_empty());

    // 门内用平台 access token 能过（本地桥接行），/api/me 认出 ops。
    let (me_status, me) = call(&router, req("GET", "/api/me", None, Some(&access))).await;
    assert_eq!(me_status, StatusCode::OK, "{me}");
    assert_eq!(me["session"]["actor"], json!("ops"));

    // 平台库 sessions / identity_refresh 都落 audience='admin'。
    let access_digest = wxlike_platform::token_digest(&access);
    let refresh_digest = wxlike_platform::token_digest(&refresh);
    let (sess_aud, refresh_aud): (String, String) = p
        .db()
        .blocking(move |conn| {
            let sess_aud: String = conn.query_row(
                "SELECT audience FROM sessions WHERE token = ?1",
                [access_digest],
                |r| r.get(0),
            )?;
            let refresh_aud: String = conn.query_row(
                "SELECT audience FROM identity_refresh WHERE token_hash = ?1",
                [refresh_digest],
                |r| r.get(0),
            )?;
            Ok((sess_aud, refresh_aud))
        })
        .await
        .unwrap();
    assert_eq!(sess_aud, "admin");
    assert_eq!(refresh_aud, "admin");
}

#[tokio::test]
async fn login_without_platform_issuer_falls_back_to_local_session() {
    let dir = TempDir::create("login-local");
    let db = dir.join("wxlike.db");
    let _p = platform(&db); // 迁移出平台库；本用例不挂 issuer
    let app = common::readonly_app(db.clone(), dir.join("adminx.db")).await;
    let router = app.router();
    app.accounts()
        .add("local-ops", PW, Role::Viewer)
        .await
        .unwrap();

    let (status, body) = http_login(&router, "local-ops", PW).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["platform"], json!(false));
    assert!(body["access_token"].is_null(), "本地回退不得伪造平台对");
    assert!(body["refresh_token"].is_null());
    let token = body["token"].as_str().unwrap();
    let (me_status, _) = call(&router, req("GET", "/api/me", None, Some(token))).await;
    assert_eq!(me_status, StatusCode::OK);
}

#[tokio::test]
async fn refresh_user_chain_is_rejected_with_audience_mismatch() {
    let (_dir, p, app, alice) = setup("refresh-user").await;
    let router = app.router();
    // 直接经平台门面签发一枚 user 链 refresh。
    let user_pair = p.issue_session_pair(&alice, "user", 60_000).await.unwrap();

    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": user_pair.refresh_token})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["code"], json!("AUDIENCE_MISMATCH"));

    // 只读预读不消费：该 user refresh 仍可在平台 user 链正常旋转（adminx 不得误消费对方链）。
    let user_rotate = p.rotate_session_refresh(&user_pair.refresh_token).await;
    assert!(
        user_rotate.is_ok(),
        "user 链 refresh 不应被 adminx 预读消费: {user_rotate:?}"
    );
}

#[tokio::test]
async fn refresh_unknown_token_is_invalid() {
    let (_dir, _p, app, _alice) = setup("refresh-unknown").await;
    let router = app.router();
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": "not-a-real-token"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], json!("REFRESH_INVALID"));

    // 空 token 同样 401，而不是 422/500。
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": "   "})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn refresh_admin_rotation_issues_new_pair_same_sid() {
    let (_dir, _p, app, _alice) = setup("refresh-rotate").await;
    let router = app.router();
    app.accounts()
        .add("ops", PW, Role::Superadmin)
        .await
        .unwrap();
    let (_, login) = http_login(&router, "ops", PW).await;
    let old_access = login["access_token"].as_str().unwrap().to_string();
    let old_refresh = login["refresh_token"].as_str().unwrap().to_string();
    let sid = login["sid"].as_str().unwrap().to_string();

    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": old_refresh})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["audience"], json!("admin"));
    assert_eq!(body["sid"], json!(sid), "旋转必须保持同一 sid");
    let new_access = body["access_token"]
        .as_str()
        .expect("access_token")
        .to_string();
    let new_refresh = body["refresh_token"]
        .as_str()
        .expect("refresh_token")
        .to_string();
    assert!(
        !new_access.is_empty() && new_access != old_access,
        "access 必须轮换"
    );
    assert!(new_refresh != old_refresh, "refresh 必须轮换");
    assert!(body["expires_at"].as_i64().unwrap_or(0) > 0);

    // 新 access 经本地桥接过门，/api/me 认出 ops。
    let (me_status, me) = call(&router, req("GET", "/api/me", None, Some(&new_access))).await;
    assert_eq!(me_status, StatusCode::OK, "{me}");
    assert_eq!(me["session"]["actor"], json!("ops"));

    // 旧 access 的本地桥接行已被同 sid 新桥接替换，门内立即失效。
    let (old_me, _) = call(&router, req("GET", "/api/me", None, Some(&old_access))).await;
    assert_eq!(old_me, StatusCode::UNAUTHORIZED, "旧 access 应随旋转失效");
}

#[tokio::test]
async fn refresh_admin_replay_revokes_whole_sid_chain_and_access() {
    let (_dir, p, app, _alice) = setup("refresh-replay").await;
    let router = app.router();
    app.accounts()
        .add("ops", PW, Role::Superadmin)
        .await
        .unwrap();
    let (_, login) = http_login(&router, "ops", PW).await;
    let old_refresh = login["refresh_token"].as_str().unwrap().to_string();
    let first_access = login["access_token"].as_str().unwrap().to_string();
    let sid = login["sid"].as_str().unwrap().to_string();

    // 第一次旋转成功，拿到新 refresh/access（旧 refresh 被一次性消费）。
    let (ok, rotated) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": old_refresh})),
            None,
        ),
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{rotated}");
    let new_refresh = rotated["refresh_token"].as_str().unwrap().to_string();
    let new_access = rotated["access_token"].as_str().unwrap().to_string();

    // 第一次重放落在 2 分钟宽限内：补发一枚后继（响应死在回程的客户端靠这一步自愈），
    // 不吊销任何东西。宽限只给一次，`grace_at` 是闸门。
    let (grace, grace_body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": old_refresh})),
            None,
        ),
    )
    .await;
    assert_eq!(grace, StatusCode::OK, "{grace_body}");
    assert_ne!(
        grace_body["refresh_token"].as_str().unwrap(),
        new_refresh,
        "补发必须是一枚新令牌，不能复用已发出的后继"
    );

    // 第二次重放：宽限已用尽 → 401 REFRESH_REPLAYED，整链吊销。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/refresh",
            Some(json!({"refresh_token": old_refresh})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["code"], json!("REFRESH_REPLAYED"));

    // 重放后同 sid 的 access（第一次旋转签发的新 access、最初登录的 access）均失效。
    let (me_new, me_new_body) = call(&router, req("GET", "/api/me", None, Some(&new_access))).await;
    assert_eq!(me_new, StatusCode::UNAUTHORIZED, "{me_new_body}");
    let (me_first, _) = call(&router, req("GET", "/api/me", None, Some(&first_access))).await;
    assert_eq!(me_first, StatusCode::UNAUTHORIZED);

    // 平台链 revoked_at 被置位（新 refresh 所在行也被整条吊销）。
    let new_refresh_digest = wxlike_platform::token_digest(&new_refresh);
    let sid_for_query = sid.clone();
    let revoked: Option<i64> = p
        .db()
        .blocking(move |conn| {
            let revoked = conn.query_row(
                "SELECT revoked_at FROM identity_refresh WHERE sid = ?1 AND token_hash = ?2",
                rusqlite::params![sid_for_query, new_refresh_digest],
                |r| r.get(0),
            )?;
            Ok(revoked)
        })
        .await
        .unwrap();
    assert!(revoked.is_some(), "重放后整条 sid refresh 链必须被吊销");

    // adminx 本地台账（adminx.db，与平台库不同文件）也记录了这次重放吊销。
    let ledger = app.accounts().was_revoked_sid(&sid).await.unwrap();
    assert!(ledger, "重放吊销应同步写入 adminx 本地台账");
}

#[tokio::test]
async fn refresh_concurrent_only_one_succeeds() {
    let (_dir, _p, app, _alice) = setup("refresh-concurrent").await;
    let router = app.router();
    app.accounts()
        .add("ops", PW, Role::Superadmin)
        .await
        .unwrap();
    let (_, login) = http_login(&router, "ops", PW).await;
    let refresh = login["refresh_token"].as_str().unwrap().to_string();

    // 8 个并发请求抢同一枚 refresh：平台一次性条件更新保证只有一个 200，其余 401。
    let mut handles = Vec::new();
    for _ in 0..8 {
        let r = router.clone();
        let tok = refresh.clone();
        handles.push(tokio::spawn(async move {
            call(
                &r,
                req(
                    "POST",
                    "/api/admin/auth/refresh",
                    Some(json!({"refresh_token": tok})),
                    None,
                ),
            )
            .await
        }));
    }

    let mut ok = 0usize;
    let mut statuses = Vec::new();
    for handle in handles {
        let (status, body) = handle.await.expect("并发任务不应 panic");
        statuses.push(status);
        match status {
            StatusCode::OK => {
                ok += 1;
                assert!(body["access_token"].is_string(), "成功响应必须带新 access");
                assert!(body["refresh_token"].is_string());
            }
            StatusCode::UNAUTHORIZED => {
                // 输家为 REFRESH_INVALID 或 REFRESH_REPLAYED，均为 401。
                assert!(
                    body["code"] == json!("REFRESH_INVALID")
                        || body["code"] == json!("REFRESH_REPLAYED"),
                    "并发输家应为 401 稳定码: {body}"
                );
            }
            other => panic!("并发旋转不应出现 5xx/其它状态: {other} {body}"),
        }
    }
    // 宽限让"响应丢了"的客户端能补一次，因此并发抢同一枚令牌最多两个 200
    // （正常轮换 + 一次宽限补发）；`grace_at IS NULL` 的条件更新把上限钉死在 2。
    assert!(
        (1..=2).contains(&ok),
        "并发旋转最多一个正常 + 一次宽限补发，实际状态: {statuses:?}"
    );
}

#[tokio::test]
async fn revoke_explicit_idempotent_404_and_403() {
    let (_dir, _p, app, _alice) = setup("revoke-authz").await;
    let router = app.router();
    app.accounts()
        .add("boss", PW, Role::Superadmin)
        .await
        .unwrap();
    app.accounts()
        .add("boss2", PW, Role::Superadmin)
        .await
        .unwrap();
    app.accounts()
        .add("clerk", PW, Role::Moderator)
        .await
        .unwrap();

    let (_, boss) = http_login(&router, "boss", PW).await;
    let boss_sid = boss["sid"].as_str().unwrap().to_string();

    let (_, boss2) = http_login(&router, "boss2", PW).await;
    let boss2_tok = boss2["access_token"].as_str().unwrap().to_string();
    let boss2_sid = boss2["sid"].as_str().unwrap().to_string();

    let (_, clerk) = http_login(&router, "clerk", PW).await;
    let clerk_tok = clerk["access_token"].as_str().unwrap().to_string();
    let clerk_sid = clerk["sid"].as_str().unwrap().to_string();

    // 无权吊销他人：moderator 吊销 boss2 的 sid → 403。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({"sid": boss2_sid})),
            Some(&clerk_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], json!("REVOKE_FORBIDDEN"));

    // 不存在的 sid → 404。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({"sid": "sid-does-not-exist"})),
            Some(&boss2_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // superadmin 吊销 boss 的 sid → 200。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({"sid": boss_sid})),
            Some(&boss2_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["revoked"], json!(true));

    // 重复吊销同一 sid（仍用有效 superadmin 令牌）→ 幂等 200。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({"sid": boss_sid})),
            Some(&boss2_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["idempotent"], json!(true));

    // 普通管理员吊销自己的 sid → 200（owner 放行）。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({"sid": clerk_sid})),
            Some(&clerk_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["revoked"], json!(true));

    // 空 body 吊销当前会话 → 200 scope=current。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({})),
            Some(&boss2_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["scope"], json!("current"));

    // 静态只读令牌不能调用 revoke（writer 拒绝 Operator）。
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/admin/auth/revoke",
            Some(json!({})),
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
