//! ADR-17 `high_priority` 瞬态帧：typing 之外，`rtc-signal` / `live.signal` /
//! `live.danmaku` 同样只能网关直投在线端，绝不落归档、不占会话 seq、不为
//! 离线收件人停放。这里用真实 QUIC hub 钉死 rtc-signal 的这三条性质。

use std::time::Duration;

use wxlike_core::custom_kind;
use wxlike_core::{Envelope, MsgBody, Store};
use wxlike_mq::memory::{MemoryMq, MemoryRoutes};
use wxlike_mq::MqRouter;
use wxlike_net::{run_mq_hub_with, MqHubOptions};
use wxlike_transport_client::Client;

async fn stack() -> (
    wxlike_net::MqHub,
    std::net::SocketAddr,
    std::sync::Arc<Store>,
) {
    let router = MqRouter::new(std::sync::Arc::new(MemoryMq::new()), MemoryRoutes::new());
    let store = std::sync::Arc::new(Store::open(None).unwrap());
    let hub = run_mq_hub_with(
        "transient-signal-test",
        "127.0.0.1:0".parse().unwrap(),
        router,
        MqHubOptions {
            auth: Some(std::sync::Arc::new(wxlike_net::auth::StaticAuth)),
            storage: Some(store.clone()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let addr = hub.local_addr().unwrap();
    (hub, addr, store)
}

fn rtc_signal(conv: &str, from: &str, to: &str) -> Envelope {
    Envelope::with_body(
        conv,
        from,
        vec![to.to_string()],
        0,
        MsgBody::Custom {
            kind: custom_kind::RTC_SIGNAL.into(),
            payload: serde_json::json!({
                "v": 1,
                "call_id": "call-1",
                "from": from,
                "to": to,
                "content": { "type": "hangup" }
            }),
        },
    )
}

async fn wait_online(hub: &wxlike_net::MqHub, count: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while hub.handle().online_users().await < count {
        assert!(
            std::time::Instant::now() < deadline,
            "hub never bound {count} users"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rtc_signal_reaches_online_peer_without_persistence() {
    let (hub, addr, store) = stack().await;
    let alice = Client::connect(addr, "localhost", "alice").await.unwrap();
    let bob = Client::connect(addr, "localhost", "bob").await.unwrap();
    wait_online(&hub, 2).await;

    alice
        .send(&rtc_signal("d-alice~bob", "alice", "bob"))
        .await
        .unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(15), bob.next_envelope())
        .await
        .expect("rtc-signal arrives while online")
        .unwrap();
    assert!(ev.is_transient_signal());
    assert!(matches!(
        &ev.body,
        MsgBody::Custom { kind, .. } if kind == custom_kind::RTC_SIGNAL
    ));

    // 给归档/镜像留出异步落盘窗口，确认瞬态帧既没有消息行也没有消费 seq。
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        store.list_messages("d-alice~bob").unwrap().is_empty(),
        "rtc-signal must never enter timeline/mailbox"
    );
    drop(alice);
    drop(bob);
    drop(hub);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rtc_signal_is_not_parked_for_offline_recipient() {
    let (hub, addr, store) = stack().await;
    let alice = Client::connect(addr, "localhost", "alice").await.unwrap();
    wait_online(&hub, 1).await;

    alice
        .send(&rtc_signal("d-alice~bob", "alice", "bob"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let bob = Client::connect(addr, "localhost", "bob").await.unwrap();
    let parked = tokio::time::timeout(Duration::from_millis(600), bob.next_envelope()).await;
    assert!(
        parked.is_err(),
        "no rtc-signal may be parked while bob was offline"
    );
    assert!(store.list_messages("d-alice~bob").unwrap().is_empty());
    drop(alice);
    drop(bob);
    drop(hub);
}
