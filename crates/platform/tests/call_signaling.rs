//! 1v1 通话信令 HTTP 契约（真实 axum router，`tower::oneshot`）。
//!
//! 覆盖任务硬性要求：
//! - 非法状态转移 → **400**（不是平台默认的 409/422）；
//! - 第三方（非通话双方）操作/读取 → **404**（不泄漏会话存在性，不是 403）；
//! - `GET /api/call/ice` 无 TURN 时精确返回
//!   `{"enabled":false,"reason":"turn_not_configured"}`，不得返回假地址；
//! - 状态机全路径：ringing→accepted→ended、ringing→declined、
//!   ringing→canceled（主叫挂断）、ringing→declined（被叫振铃挂断）。

mod common;

use axum::http::StatusCode;
use axum::Router;
use common::{app, call, platform, req, signup};
use serde_json::{json, Value};

async fn setup() -> (Router, String, String, String, String, String, String) {
    let state = platform();
    let app = app(state.clone());
    let (alice, ta) = signup(&app, "cs-alice").await;
    let (bob, tb) = signup(&app, "cs-bob").await;
    let (carol, tc) = signup(&app, "cs-carol").await;
    (app, alice, ta, bob, tb, carol, tc)
}

async fn invite(app: &Router, token: &str, callee: &str, kind: &str) -> (StatusCode, Value) {
    call(
        app,
        req(
            "POST",
            "/api/call/invite",
            Some(json!({"callee_id": callee, "kind": kind})),
            Some(token),
        ),
    )
    .await
}

fn dm_conv(a: &str, b: &str) -> String {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    format!("d-{lo}~{hi}")
}

#[tokio::test]
async fn invite_ringing_participants_can_read_third_party_404() {
    let (app, alice, ta, bob, tb, _carol, tc) = setup().await;

    let (status, body) = invite(&app, &ta, &bob, "audio").await;
    assert_eq!(status, 200, "{body}");
    let id = body["id"].as_str().expect("id").to_string();
    assert!(id.starts_with("cs_"), "会话 id 必须带 cs_ 前缀: {id}");
    assert_eq!(body["state"], json!("ringing"));
    assert_eq!(body["kind"], json!("audio"));
    assert_eq!(body["caller_id"], json!(alice));
    assert_eq!(body["callee_id"], json!(bob));
    assert_eq!(body["conv_id"], json!(dm_conv(&alice, &bob)));

    // 主叫、被叫都能读详情。
    for token in [&ta, &tb] {
        let (status, body) = call(
            &app,
            req("GET", &format!("/api/call/session/{id}"), None, Some(token)),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["state"], json!("ringing"));
    }

    // 第三方读详情 → 404（不是 403）。
    let (status, _) = call(
        &app,
        req("GET", &format!("/api/call/session/{id}"), None, Some(&tc)),
    )
    .await;
    assert_eq!(status, 404, "第三方不得读到会话");

    // 不存在的 cs_ id 也 404。
    let (status, _) = call(
        &app,
        req(
            "GET",
            "/api/call/session/cs_doesnotexist0000000000",
            None,
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, 404);

    // 第三方尝试接听 → 404。
    let (status, _) = call(
        &app,
        req("POST", &format!("/api/call/{id}/accept"), None, Some(&tc)),
    )
    .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn accept_hangup_happy_path_and_illegal_transition_400() {
    let (app, _alice, ta, bob, tb, _carol, _tc) = setup().await;
    let (_s, body) = invite(&app, &ta, &bob, "video").await;
    let id = body["id"].as_str().unwrap().to_string();

    // 被叫接听 → accepted。
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/accept"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], json!("accepted"));

    // 重复接听（已 accepted）→ 400 非法转移。
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/accept"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 400, "{body}");

    // 主叫不能接听自己发起的通话（角色错误，同样 400）。
    let (status, _) = call(
        &app,
        req("POST", &format!("/api/call/{id}/accept"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 400);

    // 被叫挂断 → ended。
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/hangup"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], json!("ended"));
    assert!(body["ended_at"].as_i64().unwrap_or(0) > 0, "结束时间应落库");

    // 终态再挂断 → 400。
    let (status, _) = call(
        &app,
        req("POST", &format!("/api/call/{id}/hangup"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 400);

    // 终态后详情仍可被双方读取，状态为 ended。
    let (status, body) = call(
        &app,
        req("GET", &format!("/api/call/session/{id}"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], json!("ended"));
}

#[tokio::test]
async fn decline_cancel_and_ringing_hangup_paths() {
    let (app, _alice, ta, bob, tb, _carol, _tc) = setup().await;

    // 被叫拒绝 → declined；之后主叫接听被拒（终态非法转移）。
    let (_s, body) = invite(&app, &ta, &bob, "audio").await;
    let id = body["id"].as_str().unwrap().to_string();
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/decline"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], json!("declined"));
    let (status, _) = call(
        &app,
        req("POST", &format!("/api/call/{id}/accept"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 400);

    // 主叫在振铃阶段挂断 → canceled。
    let (_s, body) = invite(&app, &ta, &bob, "audio").await;
    let id = body["id"].as_str().unwrap().to_string();
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/hangup"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], json!("canceled"));

    // 被叫在振铃阶段挂断 → declined。
    let (_s, body) = invite(&app, &ta, &bob, "audio").await;
    let id = body["id"].as_str().unwrap().to_string();
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/hangup"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], json!("declined"));
}

#[tokio::test]
async fn invite_rejects_self_and_unknown_callee() {
    let (app, alice, ta, bob, _tb, _carol, _tc) = setup().await;

    // 自己呼叫自己 → 422（BadInput 平台映射），不产生会话。
    let (status, _) = invite(&app, &ta, &alice, "audio").await;
    assert_eq!(status, 422);

    // 不存在的被叫（合法 id 形状但库里没有）→ 404。
    let (status, _) = invite(&app, &ta, "csnobody0000000000000000", "audio").await;
    assert_eq!(status, 404);

    // 非法 kind → 422。
    let (status, _) = invite(&app, &ta, &bob, "hologram").await;
    assert_eq!(status, 422);
}

#[tokio::test]
async fn ice_returns_honest_disabled_body_without_turn() {
    // 显式清掉 TURN 环境变量，保证测试不依赖本机 shell 配置。
    std::env::remove_var("WXLIKE_TURN_URL");
    std::env::remove_var("WXLIKE_TURN_SECRET");

    let (app, _alice, _ta, _bob, _tb, _carol, tc) = setup().await;
    let (status, body) = call(&app, req("GET", "/api/call/ice", None, Some(&tc))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"enabled": false, "reason": "turn_not_configured"}),
        "无 TURN 时必须精确返回禁用体，禁止编造地址"
    );
}

#[tokio::test]
async fn ice_requires_authentication() {
    let (app, _alice, _ta, _bob, _tb, _carol, _tc) = setup().await;
    let (status, _) = call(&app, req("GET", "/api/call/ice", None, None)).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn state_changes_emit_transient_call_signal_to_peer() {
    use common::Recorder;
    use std::sync::Arc;
    use wxlike_core::{custom_kind, MsgBody};

    let state = platform();
    let recorder = Recorder::new();
    state.set_event_sink(Arc::new(recorder.clone()));
    let app = app(state);
    let (alice, ta) = signup(&app, "cs-emit-alice").await;
    let (bob, tb) = signup(&app, "cs-emit-bob").await;

    // 主叫邀请 → 只投给被叫，状态 ringing。
    let (status, body) = invite(&app, &ta, &bob, "video").await;
    assert_eq!(status, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_string();
    let events = recorder.take();
    assert_eq!(events.len(), 1, "invite 只向对端发一条 call.signal");
    let env = &events[0];
    assert_eq!(env.sender, alice);
    assert_eq!(env.to, vec![bob.clone()]);
    assert_eq!(env.conv_id, dm_conv(&alice, &bob));
    assert_eq!(env.seq, 0, "瞬态信令不占用会话 seq");
    assert_ne!(env.msg_id, [0u8; 16], "信令带独立 msg_id 防重放");
    match &env.body {
        MsgBody::Custom { kind, payload } => {
            assert_eq!(kind, custom_kind::CALL_SIGNAL);
            assert_eq!(payload["id"], json!(id));
            assert_eq!(payload["state"], json!("ringing"));
        }
        other => panic!("call.signal 必须是 Custom body: {other:?}"),
    }

    // 被叫接听 → 反向投给主叫，状态 accepted。
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/accept"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let events = recorder.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].sender, bob);
    assert_eq!(events[0].to, vec![alice.clone()]);
    assert!(matches!(
        &events[0].body,
        MsgBody::Custom { kind, payload }
            if kind == custom_kind::CALL_SIGNAL && payload["state"] == json!("accepted")
    ));

    // 主叫挂断 → 投给被叫，状态 ended。
    let (status, body) = call(
        &app,
        req("POST", &format!("/api/call/{id}/hangup"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let events = recorder.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].sender, alice);
    assert_eq!(events[0].to, vec![bob.clone()]);
    assert!(matches!(
        &events[0].body,
        MsgBody::Custom { kind, payload }
            if kind == custom_kind::CALL_SIGNAL && payload["state"] == json!("ended")
    ));

    // 非法转移（终态再挂断）失败且不发假事件。
    let (status, _) = call(
        &app,
        req("POST", &format!("/api/call/{id}/hangup"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, 400);
    assert!(recorder.take().is_empty());
}
