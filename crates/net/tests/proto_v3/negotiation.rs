//! negotiation：由 crates/net/tests/proto_v3.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：v3 协商/v2 兼容/版本拒绝/载体一致性。

use super::*;

#[tokio::test]
async fn legacy_hello_without_clienthello_is_rejected_with_a_reason() {
    let hub = hub_with(Limits::default(), false).await;
    let mut peer = Peer::attach(&hub);
    peer.send(&WireFrame::Hello {
        token: "dave".into(),
    })
    .await;
    match peer.next().await.expect("rejection") {
        WireFrame::HelloReject { reason } => {
            assert!(reason.contains("ClientHello"), "{reason}")
        }
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert!(peer.next().await.is_none(), "拒绝后必须断开");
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
async fn a_legacy_v2_clienthello_is_refused_with_the_declared_version() {
    let hub = hub_with(Limits::default(), false).await;
    let mut peer = Peer::attach(&hub);
    peer.send(&WireFrame::ClientHello {
        device_id: "dev-old".into(),
        protocol: 2,
        caps: 0,
    })
    .await;
    match peer.next().await.expect("rejection") {
        WireFrame::HelloReject { reason } => assert!(reason.contains("2"), "{reason}"),
        other => panic!("expected a rejection, got {other:?}"),
    }
    assert!(peer.next().await.is_none(), "拒绝后必须断开");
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
