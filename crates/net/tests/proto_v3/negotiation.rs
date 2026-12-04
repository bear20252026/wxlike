//! negotiation：由 crates/net/tests/proto_v3.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：v3 协商/v2 兼容/版本拒绝/载体一致性。

use super::*;

#[tokio::test]
async fn v3_negotiates_and_a_v2_peer_is_left_alone() {
    let hub = hub_with(Limits::default(), false).await;
    // v3: the second ack frame carries the device and the version
    let mut v3 = Peer::attach(&hub);
    hello_v3(&mut v3, "carol", "dev-carol-1", &[Capability::StoredAck]).await;

    // v2 on the same hub: only HelloAck, never an Auth frame
    let mut v2 = Peer::attach(&hub);
    hello_v2(&mut v2, "dave").await;
    let late = {
        let read = framing::read_frame(&mut v2.from_hub);
        tokio::time::timeout(Duration::from_millis(300), read).await
    };
    assert!(
        late.is_err(),
        "a v2 peer must not be fed v3 downlink frames"
    );
    hub.shutdown().await;
}

#[tokio::test]
async fn an_unknown_protocol_version_is_refused_with_a_reason() {
    let hub = hub_with(Limits::default(), false).await;
    let mut peer = Peer::attach(&hub);
    peer.send(&WireFrame::ClientHello {
        device_id: "dev-x".into(),
        protocol: 9,
        caps: 0,
    })
    .await;
    let reject = peer.next().await.expect("reject");
    match reject {
        WireFrame::HelloReject { reason } => assert!(reason.contains("9"), "{reason}"),
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert!(
        peer.next().await.is_none(),
        "and then the connection is closed"
    );
    hub.shutdown().await;
}

#[tokio::test]
async fn a_v3_frame_on_a_v2_connection_closes_instead_of_silently_working() {
    let hub = hub_with(Limits::default(), false).await;
    let mut peer = Peer::attach(&hub);
    hello_v2(&mut peer, "mallory").await;
    peer.send(&WireFrame::Ack {
        conv_id: "dm".into(),
        stored_cursor: 9,
    })
    .await;
    assert!(
        peer.next().await.is_none(),
        "protocol error must end the session"
    );
    hub.shutdown().await;
}

/// The same fixture bytes must survive both carriers with identical numbering:
/// QUIC uses a length-prefixed byte stream, WebSocket is message-per-frame.
#[tokio::test]
async fn the_v3_fixture_is_identical_over_the_quic_and_ws_carriers() {
    let vectors = wxlike_net::proto::vectors();
    let blob = wxlike_net::proto::vectors_blob();
    let parsed = wxlike_net::proto::parse_vectors_blob(&blob).unwrap();
    assert_eq!(parsed.len(), vectors.len());

    // carrier 1: the QUIC framing path (u32 BE length prefix + bytes)
    let (mut w, mut r) = tokio::io::duplex(1024 * 512);
    let expected: Vec<Vec<u8>> = write_all_then_read(&mut w, &vectors, &mut r).await;

    // carrier 2: the WS path (one message == one frame, no prefix)
    let mut direct: Vec<Vec<u8>> = Vec::new();
    for v in &vectors {
        direct.push(v.frame.to_bytes().unwrap());
    }
    assert_eq!(
        expected, direct,
        "the frame bytes must not depend on the carrier's framing"
    );

    // and every frame decodes back to the same variant on both paths
    for (v, bytes) in vectors.iter().zip(&direct) {
        let back = WireFrame::from_bytes(bytes).unwrap();
        assert_eq!(format!("{back:?}"), format!("{:?}", v.frame), "{}", v.name);
    }
}
