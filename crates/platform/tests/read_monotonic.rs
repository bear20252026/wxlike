//! P0 多端已读单调性（平台层）：`POST /api/conv/{conv}/read`（conv.ack /
//! mark_conv_read_upto 的 HTTP 入口）。
//!
//! 要求：
//! * 低 seq 不能覆盖高 seq（乱序/重复 ack 不回退游标）；
//! * 并发两个不同 seq 后最终为较大值；
//! * 未读计数随游标重算（unread = head_seq - read_seq）。

mod common;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_platform::CommunityOps;

use common::{app, call, platform, req, signup};

async fn seed_channel(
    state: &wxlike_platform::PlatformState,
    alice: &str,
    bob: &str,
    n: usize,
) -> String {
    let cid = state
        .create_community(alice, "team", 100)
        .await
        .expect("community");
    state.join_community(&cid, bob).await.expect("bob joins");
    let ch = state
        .create_channel(&cid, alice, "general", "text")
        .await
        .expect("channel");
    for i in 0..n {
        state
            .send_channel_message(&ch, alice, "text", &format!("m{i}"))
            .await
            .expect("send");
    }
    ch
}

async fn post_read(
    app: &axum::Router,
    conv: &str,
    token: &str,
    seq: Option<u64>,
) -> (StatusCode, serde_json::Value) {
    let body = match seq {
        Some(s) => json!({"seq": s}),
        None => json!({}),
    };
    call(
        app,
        req(
            "POST",
            &format!("/api/conv/{conv}/read"),
            Some(body),
            Some(token),
        ),
    )
    .await
}

#[tokio::test]
async fn out_of_order_ack_never_rolls_back() {
    let state = platform();
    let app = app(state.clone());
    let (alice, _ta) = signup(&app, "alice").await;
    let (bob, tb) = signup(&app, "bob").await;
    let ch = seed_channel(&state, &alice, &bob, 6).await;

    // 先读到 3：head=6，未读 3。
    let (status, body) = post_read(&app, &ch, &tb, Some(3)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["read_seq"], json!(3));
    assert_eq!(body["unread"], json!(3));

    // 乱序再来一个更低的 1：游标必须保持 3，未读仍为 3。
    let (status, body) = post_read(&app, &ch, &tb, Some(1)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["read_seq"], json!(3), "低 seq 不得回退高 seq：{body}");
    assert_eq!(body["unread"], json!(3));

    // 重复 ack 同一个高 seq 也不改变。
    let (status, body) = post_read(&app, &ch, &tb, Some(3)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["read_seq"], json!(3));

    // 不带 seq = 读到最新 6，未读归零。
    let (status, body) = post_read(&app, &ch, &tb, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["read_seq"], json!(6));
    assert_eq!(body["unread"], json!(0));
}

#[tokio::test]
async fn concurrent_acks_finalize_at_max_seq() {
    let state = platform();
    let app = app(state.clone());
    let (alice, _ta) = signup(&app, "alice").await;
    let (bob, tb) = signup(&app, "bob").await;
    let ch = seed_channel(&state, &alice, &bob, 10).await;

    let app1 = app.clone();
    let app2 = app.clone();
    let token1 = tb.clone();
    let token2 = tb.clone();
    let conv1 = ch.clone();
    let conv2 = ch.clone();

    // 并发两个不同 seq（4 与 9），最终游标必须是较大值 9。
    let h1 = tokio::spawn(async move { post_read(&app1, &conv1, &token1, Some(4)).await });
    let h2 = tokio::spawn(async move { post_read(&app2, &conv2, &token2, Some(9)).await });
    let (r1, r2) = tokio::join!(h1, h2);
    let (s1, b1) = r1.unwrap();
    let (s2, b2) = r2.unwrap();
    assert_eq!(s1, StatusCode::OK, "{b1}");
    assert_eq!(s2, StatusCode::OK, "{b2}");

    let (status, body) = call(
        &app,
        req("GET", &format!("/api/conv/{ch}/unread"), None, Some(&tb)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["read_seq"], json!(9), "并发后最终应为较大 seq：{body}");
    assert_eq!(body["unread"], json!(1), "head=10, read=9 → 未读 1：{body}");

    // 读到最新后未读归零。
    let (status, body) = post_read(&app, &ch, &tb, Some(10)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["read_seq"], json!(10));
    assert_eq!(body["unread"], json!(0));
}
