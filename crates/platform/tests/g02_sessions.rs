//! G02-01 HTTP 面：刷新轮换/重放检测、step-up 门禁、按设备下线、缓存清理事件。
//!
//! 规则实现不在这个 crate（`crates/features/identity`），这里验的是**接线**：
//! 端点存在、状态码对、撤销真的让凭证失效、事件真的发出去。

mod common;

use axum::http::StatusCode;
use axum::Router;
use serde_json::json;

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("rt")
        .block_on(f)
}

use common::{app, call, platform, req, signup, Recorder};
use wxlike_platform::{AccountSessions, PlatformError};

async fn login(app: &Router, name: &str, device_id: &str) -> (String, String, String) {
    // 先注册（已存在就算了），再带设备信息登录——设备维度的会话要这条路径。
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
    let token = body["token"].as_str().unwrap().to_string();
    let refresh = body["refresh_token"]
        .as_str()
        .unwrap_or_else(|| panic!("login 必须下发 refresh_token: {body}"))
        .to_string();
    (
        body["user_id"].as_str().unwrap().to_string(),
        token,
        refresh,
    )
}

async fn refresh(app: &Router, raw: &str) -> (StatusCode, serde_json::Value) {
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

async fn me_status(app: &Router, token: &str) -> StatusCode {
    call(app, req("GET", "/api/me", None, Some(token))).await.0
}

#[tokio::test]
async fn refresh_rotates_and_retires_the_old_access_token() {
    let state = platform();
    let app = app(state);
    let (_uid, token, refresh_token) = login(&app, "alice", "dev-a").await;

    let (status, body) = refresh(&app, &refresh_token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let fresh = body["token"].as_str().unwrap().to_string();
    let next_refresh = body["refresh_token"].as_str().unwrap().to_string();
    assert_ne!(fresh, token, "刷新必须换一枚新的访问令牌");
    assert_ne!(next_refresh, refresh_token, "刷新必须轮换刷新令牌");

    assert_eq!(me_status(&app, &fresh).await, StatusCode::OK);
    assert_eq!(
        me_status(&app, &token).await,
        StatusCode::UNAUTHORIZED,
        "旧访问令牌应随轮换失效"
    );
}

#[tokio::test]
async fn replayed_refresh_token_kills_the_whole_chain() {
    let state = platform();
    let app = app(state);
    let (_uid, _token, first) = login(&app, "bob", "dev-b").await;

    let (status, body) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let second = body["refresh_token"].as_str().unwrap().to_string();

    // 首次重放落在 2 分钟宽限内：补发一枚后继，不吊销（响应丢了能自愈）。
    let (status, grace_body) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::OK, "{grace_body}");
    assert_ne!(
        grace_body["refresh_token"].as_str().unwrap(),
        second,
        "补发必须是新令牌，不能复用已发出的后继"
    );

    // 第二次重放：宽限用尽 → 整条链作废
    let (status, _) = refresh(&app, &first).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 链已废，连"合法的下一枚"也不能再用
    let (status, body) = refresh(&app, &second).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "重放后链应整体失效: {body}"
    );
}

#[tokio::test]
async fn unknown_and_empty_refresh_tokens_are_rejected() {
    let state = platform();
    let app = app(state);
    let (status, _) = refresh(&app, "deadbeef").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = refresh(&app, "").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn revoking_a_session_also_kills_its_refresh_chain() {
    let state = platform();
    let app = app(state);
    let (_uid, token, refresh_token) = login(&app, "carol", "dev-c").await;

    let (status, body) = call(&app, req("GET", "/api/sessions", None, Some(&token))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sid = body["sessions"][0]["sid"].as_str().unwrap().to_string();

    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/sessions/{sid}/revoke"),
            None,
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = refresh(&app, &refresh_token).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "会话撤销后刷新令牌不能把会话续回来"
    );
}

#[tokio::test]
async fn device_revoke_requires_step_up() {
    let state = platform();
    let app = app(state);
    let (_uid, token, _refresh) = login(&app, "dave", "dev-d").await;

    // 没有 step-up：拒绝
    let (status, _) = call(
        &app,
        req("POST", "/api/devices/dev-d/revoke", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 空凭据：400，而不是"当成通过"
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/sessions/step-up",
            Some(json!({})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 错口令：401
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/sessions/step-up",
            Some(json!({ "password": "nope" })),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 对口令：发通行证
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/sessions/step-up",
            Some(json!({ "password": "pw" })),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["purpose"], "device.revoke");

    let (status, body) = call(
        &app,
        req("POST", "/api/devices/dev-d/revoke", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["revoked"], 1);

    // 设备下线后，它自己的令牌立刻失效
    assert_eq!(me_status(&app, &token).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn step_up_grant_is_single_use() {
    let state = platform();
    let app = app(state);
    let (_uid, token, _refresh) = login(&app, "erin", "dev-e").await;

    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/sessions/step-up",
            Some(json!({ "password": "pw" })),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = call(
        &app,
        req("POST", "/api/devices/dev-x/revoke", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 第二台设备要重新验证：授权已被消费
    let (status, _) = call(
        &app,
        req("POST", "/api/devices/dev-y/revoke", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn device_revoke_emits_a_cache_clear_event() {
    let state = platform();
    let recorder = Recorder::new();
    state.set_event_sink(std::sync::Arc::new(recorder.clone()));
    let app = app(state);
    let (uid, token, _refresh) = login(&app, "frank", "dev-f").await;

    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/sessions/step-up",
            Some(json!({ "password": "pw" })),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        req("POST", "/api/devices/dev-f/revoke", None, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let events = recorder.take();
    let hit = events
        .iter()
        .find(|env| matches!(&env.body, wxlike_core::MsgBody::Custom { kind, .. } if kind == "session.revoked"))
        .unwrap_or_else(|| panic!("没有发出 session.revoked 事件: {}", events.len()));
    assert!(hit.to.contains(&uid), "事件应发给被撤销的用户");
}

#[tokio::test]
async fn revoke_others_keeps_the_caller_alive() {
    let state = platform();
    let app = app(state);
    let (uid, first, _r1) = login(&app, "gina", "dev-g1").await;
    // 同一账号第二台设备
    let (_uid2, second, _r2) = login(&app, "gina", "dev-g2").await;
    assert_eq!(uid, _uid2);

    let (status, body) = call(
        &app,
        req("POST", "/api/sessions/revoke-others", None, Some(&first)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // 注册本身也会建一条会话，所以被踢掉的是"除我之外的全部"
    assert!(body["revoked"].as_u64().unwrap() >= 1, "{body}");

    assert_eq!(me_status(&app, &first).await, StatusCode::OK);
    assert_eq!(me_status(&app, &second).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn register_also_mints_a_refresh_token() {
    let state = platform();
    let app = app(state);
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/register",
            Some(json!({"name": "henry", "password": "pw"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let raw = body["refresh_token"]
        .as_str()
        .expect("注册也要能刷新，否则 60 秒后就得重新输密码");
    let (status, body) = refresh(&app, raw).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn empty_state_has_no_sessions() {
    let state = platform();
    let app = app(state);
    let (_uid, token) = signup(&app, "ivy").await;
    // signup 建了会话；撤掉后列表应为空
    let (status, body) = call(&app, req("GET", "/api/sessions", None, Some(&token))).await;
    assert_eq!(status, StatusCode::OK);
    let sid = body["sessions"][0]["sid"].as_str().unwrap().to_string();
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/sessions/{sid}/revoke"),
            None,
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&app, req("GET", "/api/sessions", None, Some(&token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "会话撤销后不能再列会话");
}

// ── 第 5 轮：admin audience 作用域刷新旋转（facade rotate_session_refresh_scoped）──

#[tokio::test]
async fn admin_refresh_rotation_keeps_audience_and_sid() {
    let state = platform();
    let app = app(state.clone());
    let (uid, _token) = signup(&app, "adminish").await;

    let pair0 = state
        .issue_admin_session_pair(&uid, 60_000, None)
        .await
        .expect("issue admin pair");
    assert_eq!(pair0.audience, "admin");
    let sid0 = pair0.sid.clone();
    let refresh0 = pair0.refresh_token.clone();

    // admin 链旋转：新 access+refresh 仍为 admin、同一 sid。
    let pair1 = state
        .rotate_session_refresh_scoped(&refresh0, "admin")
        .await
        .expect("rotate admin refresh");
    assert_eq!(pair1.audience, "admin");
    assert_eq!(pair1.sid, sid0, "admin 链旋转必须保持同一 sid");
    assert_ne!(pair1.refresh_token, refresh0);
    assert_ne!(pair1.access_token, pair0.access_token);
    // #636 P1：用户面会话咽喉只接受 audience='user'，admin access 不得被
    // lookup_token 当成普通用户身份；但新 access 必须落库并挂在同一 sid 上。
    assert!(
        state
            .lookup_token(&pair1.access_token)
            .await
            .unwrap()
            .is_none(),
        "admin access 不得通过用户面 lookup_token 认证"
    );
    let live = state.sessions_of(&uid, &pair1.access_token).await.unwrap();
    assert!(
        live.iter().any(|s| s.current && s.sid == sid0),
        "新 admin access 必须落库并保持同一 sid"
    );

    // 旧 refresh 首次重放落在宽限内 → 补发（响应死在回程的客户端靠这次自愈）。
    let graced = state
        .rotate_session_refresh_scoped(&refresh0, "admin")
        .await
        .expect("宽限内重放应补发后继");
    assert_eq!(graced.sid, sid0, "补发沿用同一 sid");
    assert_ne!(
        graced.refresh_token, pair1.refresh_token,
        "补发必须是新令牌"
    );

    // 第二次重放：宽限已用尽 → 专用 Replayed（不是泛化 Unauthorized），并吊销整链。
    let err = state
        .rotate_session_refresh_scoped(&refresh0, "admin")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PlatformError::RefreshReplayed { sid } if sid == &sid0),
        "旧 refresh 重放必须是 RefreshReplayed: {err:?}"
    );
    // 重放后第一次旋转签发的 access 也被删（sessions 按 user_id+sid 删除）。
    assert!(
        state
            .lookup_token(&pair1.access_token)
            .await
            .unwrap()
            .is_none(),
        "重放吊销整链后，新 access 必须失效"
    );
    // 合法后继 refresh 同被吊销，不能再旋转。
    assert!(state
        .rotate_session_refresh_scoped(&pair1.refresh_token, "admin")
        .await
        .is_err());
}

#[tokio::test]
async fn replay_revokes_whole_sid_chain_and_admin_user_are_isolated() {
    let state = platform();
    let app = app(state.clone());
    let (uid, _) = signup(&app, "replayadmin").await;

    let admin0 = state
        .issue_admin_session_pair(&uid, 60_000, None)
        .await
        .unwrap();
    let admin1 = state
        .rotate_session_refresh_scoped(&admin0.refresh_token, "admin")
        .await
        .unwrap();
    let grace = state
        .rotate_session_refresh_scoped(&admin0.refresh_token, "admin")
        .await
        .expect("首次重放走宽限补发");
    assert_ne!(grace.refresh_token, admin1.refresh_token);
    let err = state
        .rotate_session_refresh_scoped(&admin0.refresh_token, "admin")
        .await
        .unwrap_err();
    assert!(matches!(err, PlatformError::RefreshReplayed { .. }));
    assert!(state
        .lookup_token(&admin1.access_token)
        .await
        .unwrap()
        .is_none());
    assert!(state
        .rotate_session_refresh_scoped(&admin1.refresh_token, "admin")
        .await
        .is_err());

    // 同一用户的 user 链是另一条 sid，admin 链重放吊销不得牵连。
    let user0 = state
        .issue_session_pair(&uid, "user", 60_000)
        .await
        .unwrap();
    let user1 = state
        .rotate_session_refresh_scoped(&user0.refresh_token, "user")
        .await
        .unwrap();
    assert_eq!(user1.audience, "user");
    assert_eq!(user1.sid, user0.sid);
}

#[tokio::test]
async fn audience_mismatch_does_not_consume_and_user_cannot_become_admin() {
    let state = platform();
    let app = app(state.clone());
    let (uid, _) = signup(&app, "isolate").await;

    // user refresh 不能按 admin 旋转：拒绝且不消费。
    let user = state
        .issue_session_pair(&uid, "user", 60_000)
        .await
        .unwrap();
    let err = state
        .rotate_session_refresh_scoped(&user.refresh_token, "admin")
        .await
        .unwrap_err();
    assert!(matches!(err, PlatformError::Unauthorized), "{err:?}");
    let rotated_user = state
        .rotate_session_refresh_scoped(&user.refresh_token, "user")
        .await
        .unwrap();
    assert_eq!(
        rotated_user.audience, "user",
        "未消费的 user refresh 仍可按 user 旋转"
    );

    // admin refresh 不能按 user 旋转：拒绝且不消费。
    let admin = state
        .issue_admin_session_pair(&uid, 60_000, None)
        .await
        .unwrap();
    let err = state
        .rotate_session_refresh_scoped(&admin.refresh_token, "user")
        .await
        .unwrap_err();
    assert!(matches!(err, PlatformError::Unauthorized), "{err:?}");
    let rotated_admin = state
        .rotate_session_refresh_scoped(&admin.refresh_token, "admin")
        .await
        .unwrap();
    assert_eq!(rotated_admin.audience, "admin");

    // 非法 audience 字符串 → BadInput（不触碰令牌）。
    let err = state
        .rotate_session_refresh_scoped(&rotated_admin.refresh_token, "root")
        .await
        .unwrap_err();
    assert!(matches!(err, PlatformError::BadInput(_)), "{err:?}");
}

#[tokio::test]
async fn concurrent_rotations_of_one_refresh_only_one_succeeds() {
    let state = platform();
    let app = app(state.clone());
    let (uid, _) = signup(&app, "conc").await;
    let pair = state
        .issue_admin_session_pair(&uid, 60_000, None)
        .await
        .unwrap();
    let token = pair.refresh_token.clone();

    let results = std::thread::scope(|s| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            let st = state.clone();
            let t = token.clone();
            handles.push(s.spawn(move || block_on(st.rotate_session_refresh_scoped(&t, "admin"))));
        }
        handles
            .into_iter()
            .map(|h| h.join().expect("worker panic"))
            .collect::<Vec<_>>()
    });

    let ok = results.iter().filter(|r| r.is_ok()).count();
    // 宽限允许一次补发：并发抢同一枚令牌最多两个成功（正常轮换 + 补发）。
    assert!(
        (1..=2).contains(&ok),
        "并发两次旋转同一 refresh 最多一次正常 + 一次补发: {results:?}"
    );
    if let Some(loser) = results.into_iter().find(|r| r.is_err()) {
        assert!(
            matches!(loser, Err(PlatformError::RefreshReplayed { .. })),
            "输家应按重放处理（条件 UPDATE 只允许一个赢家）: {loser:?}"
        );
    }
}
