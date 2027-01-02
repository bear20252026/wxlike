//! ack_resume：由 crates/net/tests/proto_v3.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：ACK 退休/旧版 ACK/断点续传。

use super::*;

#[tokio::test]
async fn stored_ack_is_what_retires_a_parked_frame_not_the_write() {
    let offline = MemoryOffline::new(500);
    let mailbox = Arc::new(wxlike_message::MessageStore::open(None).unwrap());
    let hub = {
        let opts = MqHubOptions {
            auth: Some(Arc::new(StaticAuth)),
            offline: offline.clone(),
            mailbox: Some(mailbox.clone() as Arc<dyn wxlike_message::MessageStorePort>),
            limits: Limits::default(),
            ..Default::default()
        };
        run_mq_hub_with(
            "hub-stored",
            "127.0.0.1:0".parse().unwrap(),
            MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new()),
            opts,
        )
        .await
        .unwrap()
    };
    // bob is nowhere online: the frame is parked
    let alice =
        wxlike_transport_client::Client::connect(hub.local_addr().unwrap(), "localhost", "alice")
            .await
            .unwrap();
    alice
        .send(&Envelope::direct(
            "dm",
            "alice",
            vec!["bob".into()],
            0,
            "hello bob",
        ))
        .await
        .unwrap();
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(offline.depth("bob").await.unwrap(), 1, "parked while away");

    // v3 with StoredAck: the frame is written but stays owed until acked
    let mut peer = Peer::attach(&hub);
    hello_v3(&mut peer, "bob", "dev-bob-1", &[Capability::StoredAck]).await;
    let got = peer.next().await.expect("parked frame");
    assert!(matches!(got, WireFrame::Msg(_)), "{got:?}");
    assert_eq!(
        offline.depth("bob").await.unwrap(),
        1,
        "a socket write must not delete the only copy"
    );

    // the client dies before persisting: the row goes back, it is not lost
    peer.drop_link();
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        offline.depth("bob").await.unwrap(),
        1,
        "requeued after the connection died"
    );

    // reconnect, then acknowledge what the device actually stored
    let mut peer = Peer::attach(&hub);
    hello_v3(
        &mut peer,
        "bob",
        "dev-bob-1",
        &[Capability::StoredAck, Capability::Resume],
    )
    .await;
    let again = peer.next().await.expect("redelivered frame");
    let seq = match again {
        WireFrame::Msg(env) => env.seq,
        other => panic!("expected the message again, got {other:?}"),
    };
    assert!(seq > 0, "the hub stamps the mailbox seq onto the frame");
    peer.send(&WireFrame::Ack {
        conv_id: "dm".into(),
        stored_cursor: seq,
    })
    .await;
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        offline.depth("bob").await.unwrap(),
        0,
        "stored ack retired it"
    );
    // and the device cursor is the same fact on the same row
    assert_eq!(
        mailbox.device_cursor("dev-bob-1", "dm").unwrap().0,
        seq,
        "per-device persisted cursor advanced"
    );
    assert_eq!(mailbox.delivery_depth(Some("bob")).unwrap(), 0);
    peer.expect_quiet().await;
    hub.shutdown().await;
}

#[tokio::test]
async fn a_peer_without_stored_ack_keeps_ack_on_socket_write() {
    let offline = MemoryOffline::new(500);
    let hub = hub_with_store(Limits::default(), false, offline.clone()).await;
    let alice =
        wxlike_transport_client::Client::connect(hub.local_addr().unwrap(), "localhost", "alice")
            .await
            .unwrap();
    alice
        .send(&Envelope::direct(
            "dm",
            "alice",
            vec!["bob".into()],
            3,
            "no-stored-ack",
        ))
        .await
        .unwrap();
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut peer = Peer::attach(&hub);
    hello_v3(&mut peer, "bob", "dev-bob", &[]).await;
    let got = peer.next().await.expect("parked frame");
    assert!(matches!(got, WireFrame::Msg(_)), "{got:?}");
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // the observable difference between the two protocol generations: v2 has no
    // way to say "stored", so the hub retires on write, exactly as before
    assert_eq!(
        offline.depth("bob").await.unwrap(),
        0,
        "v2 acknowledgement is unchanged"
    );
    hub.shutdown().await;
}

#[tokio::test]
async fn resume_answers_with_the_range_the_device_is_missing() {
    let offline = MemoryOffline::new(500);
    let mailbox = Arc::new(wxlike_message::MessageStore::open(None).unwrap());
    let hub = {
        let opts = MqHubOptions {
            auth: Some(Arc::new(StaticAuth)),
            offline: offline.clone(),
            mailbox: Some(mailbox.clone() as Arc<dyn wxlike_message::MessageStorePort>),
            limits: Limits::default(),
            ..Default::default()
        };
        run_mq_hub_with(
            "hub-resume",
            "127.0.0.1:0".parse().unwrap(),
            MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new()),
            opts,
        )
        .await
        .unwrap()
    };
    let alice =
        wxlike_transport_client::Client::connect(hub.local_addr().unwrap(), "localhost", "alice")
            .await
            .unwrap();
    for text in ["one", "two", "three"] {
        alice
            .send(&Envelope::direct(
                "dm",
                "alice",
                vec!["bob".into()],
                0,
                text,
            ))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() >= 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let mut peer = Peer::attach(&hub);
    hello_v3(
        &mut peer,
        "bob",
        "dev-bob-1",
        &[Capability::StoredAck, Capability::Resume],
    )
    .await;
    // the flush already delivered 1..=3; drain them without acking
    for _ in 0..3 {
        assert!(matches!(peer.next().await, Some(WireFrame::Msg(_))));
    }
    peer.drop_link();
    for _ in 0..60 {
        if offline.depth("bob").await.unwrap() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // reconnect and say where the device really stopped: after seq 1
    let mut peer = Peer::attach(&hub);
    hello_v3(
        &mut peer,
        "bob",
        "dev-bob-1",
        &[Capability::StoredAck, Capability::Resume],
    )
    .await;
    peer.send(&WireFrame::Resume {
        conv_id: "dm".into(),
        cursor: 1,
    })
    .await;
    let mut saw_range = false;
    for _ in 0..8 {
        match peer.next().await {
            Some(WireFrame::Msg(_)) => {}
            Some(WireFrame::Event {
                conv_id,
                from_seq,
                to_seq,
                gap,
            }) => {
                assert_eq!(conv_id, "dm");
                assert_eq!(from_seq, 2, "everything after the reported cursor");
                assert!(to_seq >= 3, "head of {to_seq}");
                assert!(!gap, "three messages is one page, not a resync");
                saw_range = true;
                break;
            }
            Some(other) => panic!("unexpected downlink {other:?}"),
            None => break,
        }
    }
    assert!(
        saw_range,
        "the hub never answered the Resume with a range hint"
    );
    hub.shutdown().await;
}
