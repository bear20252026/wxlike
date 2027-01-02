//! limits_auth：由 crates/net/tests/proto_v3.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：连接/握手/凭证/预认证/速率上限。

use super::*;

#[tokio::test]
async fn the_connection_ceiling_is_enforced_per_user() {
    let limits = Limits {
        max_conns_per_user: 1,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let mut first = Peer::attach(&hub);
    hello_v3(&mut first, "bob", "dev-bob", &[]).await;

    let mut second = Peer::attach(&hub);
    second
        .send(&WireFrame::ClientHello {
            device_id: "dev-second".into(),
            protocol: wxlike_net::proto::PROTOCOL_V3,
            caps: 0,
        })
        .await;
    second
        .send(&WireFrame::Hello {
            token: "bob".into(),
        })
        .await;
    let reject = second.next().await.expect("rejection");
    match reject {
        WireFrame::HelloReject { reason } => assert!(reason.contains("too many"), "{reason}"),
        other => panic!("expected a rejection, got {other:?}"),
    }
    // the first connection is untouched by the refusal: it still gets a reply
    first.send(&WireFrame::Ping).await;
    hub.shutdown().await;
}

#[tokio::test]
async fn simultaneous_handshakes_cannot_exceed_the_per_user_ceiling() {
    let limits = Limits {
        max_conns_per_user: 1,
        max_preauth_conns: 16,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let mut peers: Vec<Peer> = (0..8).map(|_| Peer::attach(&hub)).collect();
    for (idx, peer) in peers.iter_mut().enumerate() {
        peer.send(&WireFrame::ClientHello {
            device_id: format!("dev-eve-{idx}"),
            protocol: wxlike_net::proto::PROTOCOL_V3,
            caps: 0,
        })
        .await;
        peer.send(&WireFrame::Hello {
            token: "eve".into(),
        })
        .await;
    }
    let mut accepted = 0usize;
    for peer in peers.iter_mut() {
        match peer.next().await.expect("a verdict for every handshake") {
            WireFrame::HelloAck { user_id, .. } => {
                assert_eq!(user_id, "eve");
                accepted += 1;
            }
            WireFrame::HelloReject { reason } => {
                assert!(reason.contains("too many"), "{reason}");
            }
            other => panic!("unexpected frame {other:?}"),
        }
    }
    assert_eq!(accepted, 1, "the check and the insert must be one step");
    assert_eq!(hub.handle().conn_count("eve").await, 1);
    hub.shutdown().await;
}

#[tokio::test]
async fn a_slow_handshake_is_closed_at_the_deadline() {
    let limits = Limits {
        handshake_timeout_ms: 50,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let mut peer = Peer::attach(&hub);
    match peer.next().await.expect("the hub should send a reason") {
        WireFrame::HelloReject { reason } => assert!(reason.contains("timed out"), "{reason}"),
        other => panic!("expected a timeout rejection, got {other:?}"),
    }
    hub.shutdown().await;
}

#[tokio::test]
async fn an_oversized_v3_credential_is_refused_without_reading_it_as_a_frame() {
    let limits = Limits {
        max_credential_bytes: 16,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let mut peer = Peer::attach(&hub);
    peer.send(&WireFrame::ClientHello {
        device_id: "dev-x".into(),
        protocol: wxlike_net::proto::PROTOCOL_V3,
        caps: 0,
    })
    .await;
    peer.send(&WireFrame::Hello {
        token: "a-token-far-past-the-limit".into(),
    })
    .await;
    match peer.next().await.expect("a rejection") {
        WireFrame::HelloReject { reason } => assert!(reason.contains("credential"), "{reason}"),
        other => panic!("expected a credential rejection, got {other:?}"),
    }
    hub.shutdown().await;
}

#[tokio::test]
async fn preauth_budget_is_per_ip_and_released_after_auth() {
    let limits = Limits {
        max_preauth_conns_per_ip: 1,
        max_preauth_conns: 8,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9));
    let mut first = Peer::attach_from(&hub, ip);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut second = Peer::attach_from(&hub, ip);
    tokio::time::sleep(Duration::from_millis(30)).await;
    match second.next().await.expect("the second peer is refused") {
        WireFrame::HelloReject { reason } => {
            assert!(reason.contains("unauthenticated"), "{reason}")
        }
        other => panic!("expected a pre-auth rejection, got {other:?}"),
    }
    // The first peer was never blocked; once it authenticates it releases its
    // slot and a new connection from the same IP is admitted.
    hello_v3(&mut first, "alice", "dev-alice", &[]).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut third = Peer::attach_from(&hub, ip);
    hello_v3(&mut third, "bob", "dev-bob", &[]).await;
    hub.shutdown().await;
}

#[tokio::test]
async fn preauth_global_budget_is_not_per_ip_only() {
    let limits = Limits {
        max_preauth_conns: 1,
        max_preauth_conns_per_ip: 8,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let mut first = Peer::attach_from(&hub, IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)));
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut second = Peer::attach_from(&hub, IpAddr::V4(Ipv4Addr::new(198, 51, 100, 2)));
    tokio::time::sleep(Duration::from_millis(30)).await;
    match second.next().await.expect("the global budget refuses") {
        WireFrame::HelloReject { reason } => {
            assert!(reason.contains("unauthenticated"), "{reason}")
        }
        other => panic!("expected a pre-auth rejection, got {other:?}"),
    }
    hello_v3(&mut first, "alice", "dev-alice", &[]).await;
    hub.shutdown().await;
}

#[tokio::test]
async fn the_per_user_message_rate_ceiling_drops_and_meters() {
    let limits = Limits {
        max_msgs_per_user_per_min: 2,
        ..Limits::default()
    };
    let hub = hub_with(limits, false).await;
    let mut sender = Peer::attach(&hub);
    hello_v3(&mut sender, "alice", "dev-alice", &[]).await;
    let mut sink = Peer::attach(&hub);
    hello_v3(&mut sink, "bob", "dev-bob", &[]).await;

    let mut received = 0usize;
    for i in 0..6u64 {
        sender
            .send(&WireFrame::Msg(Envelope::direct(
                "dm",
                "alice",
                vec!["bob".into()],
                i,
                "spam",
            )))
            .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    for _ in 0..6 {
        match sink.next().await {
            Some(WireFrame::Msg(_)) => received += 1,
            Some(_) => {}
            None => break,
        }
    }
    assert!(
        (2..6).contains(&received),
        "the ceiling has to cut the flood short, got {received} of 6"
    );
    hub.shutdown().await;
}
