//! lifecycle_routes：由 crates/net/tests/proto_v3.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：吊销凭证断连/陈旧连接不得解绑路由。

use super::*;

#[tokio::test]
async fn a_revoked_credential_stops_the_connection_at_the_next_frame() {
    struct Revoker {
        revoked: std::sync::atomic::AtomicBool,
    }
    #[async_trait::async_trait]
    impl HubAuthenticator for Revoker {
        async fn authenticate(&self, token: &str) -> Option<HubIdentity> {
            if token == "alice" {
                Some(HubIdentity {
                    user_id: "alice".into(),
                    session_id: "s-1".into(),
                })
            } else {
                None
            }
        }

        async fn is_revoked(&self, _token: &str) -> bool {
            self.revoked.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    let offline = MemoryOffline::new(500);
    let revoker = Arc::new(Revoker {
        revoked: std::sync::atomic::AtomicBool::new(false),
    });
    let hub = run_mq_hub_with(
        "hub-revoke",
        "127.0.0.1:0".parse().unwrap(),
        MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new()),
        MqHubOptions {
            auth: Some(revoker.clone()),
            offline,
            limits: Limits::default(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut peer = Peer::attach(&hub);
    hello_v3(&mut peer, "alice", "dev-alice", &[]).await;
    revoker
        .revoked
        .store(true, std::sync::atomic::Ordering::Relaxed);
    peer.send(&WireFrame::Ping).await;
    assert!(
        peer.next().await.is_none(),
        "a revoked token must not keep receiving for a whole heartbeat"
    );
    hub.shutdown().await;
}

#[tokio::test]
async fn a_stale_connection_cannot_unbind_a_route_it_no_longer_owns() {
    let routes = MemoryRoutes::new();
    let hub = run_mq_hub_with(
        "hub-gen",
        "127.0.0.1:0".parse().unwrap(),
        MqRouter::new(Arc::new(MemoryMq::new()), routes.clone()),
        MqHubOptions {
            auth: Some(Arc::new(StaticAuth)),
            offline: MemoryOffline::new(500),
            limits: Limits::default(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut old = Peer::attach(&hub);
    hello_v3(&mut old, "bob", "dev-bob", &[]).await;
    assert_eq!(
        routes.route_of("bob").await.unwrap(),
        Some("hub-gen".into())
    );

    // a newer bind takes the route (what happens when the client reconnects
    // while the old socket is still half-alive)
    let fresh = routes.bind_route("bob", "hub-gen").await.unwrap();
    assert!(fresh > 0);

    old.drop_link();
    for _ in 0..60 {
        if routes.renew_route("bob", "hub-gen", fresh).await.unwrap() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        routes.route_of("bob").await.unwrap(),
        Some("hub-gen".into()),
        "the dying old connection must not clear the newer route"
    );
    hub.shutdown().await;
}
