//! WP-05 A2 / #683：媒体引用 `MsgBody::Bytes(media_id)` 经 QUIC hub 投递，
//! hub 只承载内容寻址 id，绝不随帧携带媒体字节。
//!
//! #683 收口说明：旧 platform 私有 `POST/GET /api/media` HTTP 面已删除，媒体
//! 上传/下载（含 Range、缩略图、签名 URL）统一由 server 组合根挂载的 `/api/v1/*`
//! media 管线承担，其端到端字节一致性由 `server/tests/media_mount.rs` 与
//! `crates/features/media` 测试覆盖。本测试只保留 **wxlike-net 自身的职责**：
//! 引用帧在线/离线经 hub 可靠投递，且帧内不携带媒体字节。

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tower::ServiceExt as _;
use wxlike_core::Envelope;
use wxlike_core::MsgBody;
use wxlike_mq::{memory::MemoryMq, memory::MemoryRoutes, MqRouter};
use wxlike_net::{run_mq_hub, HubHandle};
use wxlike_platform::{Platform, PlatformOptions};
use wxlike_transport_client::Client;

struct HubSink(HubHandle);

#[async_trait::async_trait]
impl wxlike_platform::EventSink for HubSink {
    async fn publish(&self, env: Envelope) -> anyhow::Result<()> {
        self.0.publish(&env).await
    }
}

async fn post_json(
    app: &axum::Router,
    path: &str,
    body: Value,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn sha_of(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// 在绑定 hub sink 的内存平台上注册一个账号，返回 `(user_id, token)`。
async fn register(app: &axum::Router, name: &str) -> (String, String) {
    let (status, reply) = post_json(
        app,
        "/api/register",
        json!({"name": name, "password": "pw"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "register {name}: {reply}");
    (
        reply["user_id"].as_str().unwrap().to_string(),
        reply["token"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn image_reference_round_trips_through_the_hub() {
    let router = MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new());
    let hub = run_mq_hub("hub-1", "127.0.0.1:0".parse().unwrap(), router)
        .await
        .unwrap();
    let addr = hub.local_addr().unwrap();

    let platform = Platform::in_memory_with(PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        ..Default::default()
    })
    .unwrap()
    .shared();
    platform.set_event_sink(Arc::new(HubSink(hub.handle())));
    let app = Platform::router(platform.clone());

    let (alice, _alice_token) = register(&app, "alice").await;
    let (bob, _bob_token) = register(&app, "bob").await;

    // both online
    let ac = Client::connect(addr, "localhost", alice.clone())
        .await
        .unwrap();
    let bc = Client::connect(addr, "localhost", bob.clone())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    // 媒体引用是内容寻址 id（真实上传在 /api/v1 管线完成，见 server 集成测试）。
    let original = b"png-bytes-reference-through-the-hub";
    let media_id = sha_of(original);
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);

    // the message carries only the reference, not the bytes
    let msg = Envelope::with_body(
        conv,
        alice.clone(),
        vec![bob.clone()],
        1,
        MsgBody::Bytes(media_id.as_bytes().to_vec()),
    );
    ac.send(&msg).await.unwrap();

    let got = tokio::time::timeout(Duration::from_secs(5), bc.next_envelope())
        .await
        .expect("bob receives the media reference")
        .unwrap();
    let referenced = match &got.body {
        MsgBody::Bytes(b) => String::from_utf8_lossy(b).to_string(),
        other => panic!("expected Bytes, got {other:?}"),
    };
    assert_eq!(
        referenced, media_id,
        "the frame carries the id, nothing else"
    );
    assert!(
        !matches!(&got.body, MsgBody::Bytes(b) if b.len() > 128),
        "no image bytes rode along with the message"
    );

    // 接收方按 id 经 /api/v1/objects/{id}/access + 签名 URL 取字节的闭环，
    // 已在 server/tests/media_mount.rs 覆盖；net 层不重复 HTTP 媒体下载。
}

#[tokio::test]
async fn media_reference_survives_offline_delivery() {
    // bob connects only after the message was parked; the id must still resolve
    let router = MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new());
    let hub = run_mq_hub("hub-1", "127.0.0.1:0".parse().unwrap(), router)
        .await
        .unwrap();
    let addr = hub.local_addr().unwrap();

    let platform = Platform::in_memory_with(PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        ..Default::default()
    })
    .unwrap()
    .shared();
    platform.set_event_sink(Arc::new(HubSink(hub.handle())));
    let app = Platform::router(platform.clone());

    let (alice, _alice_token) = register(&app, "alice").await;
    let (carol, _carol_token) = register(&app, "carol").await;

    let ac = Client::connect(addr, "localhost", alice.clone())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;

    let payload = b"pdf-ish attachment bytes";
    let media_id = sha_of(payload);
    let conv = wxlike_platform::direct_conv_id(&alice, &carol);

    ac.send(&Envelope::with_body(
        conv,
        alice.clone(),
        vec![carol.clone()],
        1,
        MsgBody::Bytes(media_id.as_bytes().to_vec()),
    ))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let cc = Client::connect(addr, "localhost", carol.clone())
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), cc.next_envelope())
        .await
        .expect("parked media reference is flushed on Hello")
        .unwrap();
    let id = match &got.body {
        MsgBody::Bytes(b) => String::from_utf8_lossy(b).to_string(),
        other => panic!("expected Bytes, got {other:?}"),
    };
    assert_eq!(id, media_id);
}
