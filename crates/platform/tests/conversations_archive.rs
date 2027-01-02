//! P0 会话归档（平台层）：`POST /api/conv/{conv}/archive`。
//!
//! 覆盖：归档/取消、按用户维度隔离（同一会话不同用户互不影响）、
//! 非成员 403、未登录 401、缺字段 422、无投影会话 404。
//! 列表默认过滤（GET /api/conversations）在 server 集成测试里端到端覆盖。

mod common;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_platform::CommunityOps;

use common::{app, call, platform, req, signup};

/// 建一个带消息的频道（频道消息会镜像进信箱，产生 conversation_projection）。
/// 返回 `(community_id, channel_id)`：加入社区必须用 community id，
/// 归档 / 已读等会话操作使用 channel id。
async fn seeded_channel(state: &wxlike_platform::PlatformState, alice: &str) -> (String, String) {
    let cid = state
        .create_community(alice, "team", 100)
        .await
        .expect("community");
    let ch = state
        .create_channel(&cid, alice, "general", "text")
        .await
        .expect("channel");
    for i in 0..2 {
        state
            .send_channel_message(&ch, alice, "text", &format!("m{i}"))
            .await
            .expect("send");
    }
    (cid, ch)
}

#[tokio::test]
async fn archive_toggle_is_per_user_and_isolated() {
    let state = platform();
    let app = app(state.clone());
    let (alice, ta) = signup(&app, "alice").await;
    let (bob, tb) = signup(&app, "bob").await;

    let (cid, ch) = seeded_channel(&state, &alice).await;
    state.join_community(&cid, &bob).await.expect("bob joins");

    // alice 归档。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{ch}/archive"),
            Some(json!({"archived": true})),
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archived"], true);
    assert_eq!(body["conv_id"], ch);
    assert!(body["version"].as_u64().unwrap_or(0) >= 1);

    // 存储层：alice 已归档。
    let store = state.message_port().expect("mailbox");
    assert!(
        store
            .conversation_prefs(&alice, &ch)
            .await
            .unwrap()
            .archived
    );

    // 跨用户隔离：bob 的归档标记不受影响（默认未归档）。
    assert!(
        !store.conversation_prefs(&bob, &ch).await.unwrap().archived,
        "归档必须按用户维度存储，bob 不应被 alice 的归档影响"
    );

    // bob 自己归档，互不覆盖。
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{ch}/archive"),
            Some(json!({"archived": true})),
            Some(&tb),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(store.conversation_prefs(&bob, &ch).await.unwrap().archived);
    assert!(
        store
            .conversation_prefs(&alice, &ch)
            .await
            .unwrap()
            .archived
    );

    // alice 取消归档；bob 仍归档。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{ch}/archive"),
            Some(json!({"archived": false})),
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archived"], false);
    assert!(
        !store
            .conversation_prefs(&alice, &ch)
            .await
            .unwrap()
            .archived
    );
    assert!(store.conversation_prefs(&bob, &ch).await.unwrap().archived);
}

#[tokio::test]
async fn archive_requires_membership_and_auth() {
    let state = platform();
    let app = app(state.clone());
    let (alice, ta) = signup(&app, "alice").await;
    let (_eve, te) = signup(&app, "eve").await;

    let (_cid, ch) = seeded_channel(&state, &alice).await;

    // 非成员 eve → 403（不区分会话是否存在，避免存在性探针）。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{ch}/archive"),
            Some(json!({"archived": true})),
            Some(&te),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // 未登录 → 401。
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{ch}/archive"),
            Some(json!({"archived": true})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 缺 archived 字段 → 422（显式契约，不静默当 false）。
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{ch}/archive"),
            Some(json!({})),
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn archive_without_projection_returns_404() {
    let state = platform();
    let app = app(state.clone());
    let (alice, ta) = signup(&app, "alice").await;
    let (bob, _tb) = signup(&app, "bob").await;

    // 直聊 id 可预测且 alice 是参与者，但从未产生消息 → 无 conversation_projection。
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/conv/{conv}/archive"),
            Some(json!({"archived": true})),
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "无投影会话应 404：{body}");
}
