//! G03-04 acceptance: protocol v3 over the hub's real serve loop, plus the
//! carrier-shared fixture.
//!
//! The connection here is an in-process frame pipe attached with
//! `HubHandle::attach_transport`, so `serve_transport` — the same code path a
//! QUIC or WebSocket peer runs — is what these tests exercise. The v2 paths stay
//! covered by the existing QUIC/WS suites (`offline_reconnect`, `multi_device`,
//! `route_lease`), which is what "旧协议兼容" has to mean in practice.

// 根文件位于 tests/proto_v3/main.rs；由 crates/net/tests/proto_v3.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

use std::net::{IpAddr, Ipv4Addr};

use std::sync::Arc;

use std::time::Duration;

use tokio::io::DuplexStream;

use wxlike_core::Envelope;

use wxlike_mq::memory::{MemoryMq, MemoryRoutes};

use wxlike_mq::{MqRouter, RouteTable};

use wxlike_net::auth::{HubAuthenticator, HubIdentity, StaticAuth};

use wxlike_net::conn::{FrameRx, FrameTx, PeerConn};

use wxlike_net::offline::{MemoryOffline, OfflineStore};

use wxlike_net::policy::Limits;

use wxlike_net::proto::{caps_bits, Capability, Vector};

use wxlike_net::wire::WireFrame;

use wxlike_net::{framing, run_mq_hub_with, MqHub, MqHubOptions};

/// Hub-facing end of a test connection: the hub writes into `from_hub`, reads
/// from `to_hub`. Dropping both halves is how a test "pulls the cable".
struct WriteHalf(DuplexStream);

struct ReadHalf(DuplexStream);

#[async_trait::async_trait]
impl FrameTx for WriteHalf {
    async fn send_frame(&mut self, frame: &[u8]) -> anyhow::Result<()> {
        framing::write_frame(&mut self.0, frame).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl FrameRx for ReadHalf {
    async fn read_frame(&mut self) -> anyhow::Result<Vec<u8>> {
        Ok(framing::read_frame(&mut self.0).await?)
    }
}

struct Peer {
    to_hub: DuplexStream,
    from_hub: DuplexStream,
}

impl Peer {
    /// Attach a fresh connection to the hub and return the client halves.
    fn attach(hub: &MqHub) -> Self {
        Self::attach_inner(hub, None)
    }

    /// Same, but presents a peer IP to the pre-auth per-IP budget.
    fn attach_from(hub: &MqHub, ip: IpAddr) -> Self {
        Self::attach_inner(hub, Some(ip))
    }

    fn attach_inner(hub: &MqHub, ip: Option<IpAddr>) -> Self {
        let (hub_out, client_in) = tokio::io::duplex(64 * 1024);
        let (client_out, hub_in) = tokio::io::duplex(64 * 1024);
        let mut conn = PeerConn::new(Box::new(WriteHalf(hub_out)), Box::new(ReadHalf(hub_in)));
        if let Some(ip) = ip {
            conn = conn.with_peer_ip(ip);
        }
        hub.handle().attach_transport(conn);
        Self {
            to_hub: client_out,
            from_hub: client_in,
        }
    }

    async fn send(&mut self, frame: &WireFrame) {
        let bytes = frame.to_bytes().expect("encode");
        framing::write_frame(&mut self.to_hub, &bytes)
            .await
            .expect("send frame");
    }

    /// Next frame from the hub, or `None` if the hub closed the connection.
    async fn next(&mut self) -> Option<WireFrame> {
        let read = framing::read_frame(&mut self.from_hub);
        match tokio::time::timeout(Duration::from_secs(2), read).await {
            Ok(Ok(bytes)) => WireFrame::from_bytes(&bytes).ok(),
            _ => None,
        }
    }

    /// Nothing more is coming (used after an ack: no re-delivery expected).
    async fn expect_quiet(&mut self) {
        let read = framing::read_frame(&mut self.from_hub);
        assert!(
            tokio::time::timeout(Duration::from_millis(400), read)
                .await
                .is_err(),
            "the hub sent a frame that should have stayed retired"
        );
    }

    /// Pulling the cable: both halves go away and the serve loop sees EOF.
    fn drop_link(self) {
        let Self { to_hub, from_hub } = self;
        drop(to_hub);
        drop(from_hub);
    }
}

/// v2 handshake: `Hello{token}` only.
async fn hello_v2(peer: &mut Peer, user: &str) {
    peer.send(&WireFrame::Hello {
        token: user.to_string(),
    })
    .await;
    let ack = peer.next().await.expect("hello ack");
    assert!(
        matches!(&ack, WireFrame::HelloAck { user_id, .. } if user_id == user),
        "{ack:?}"
    );
}

/// v3 handshake: `ClientHello{device}` then the same credential frame.
async fn hello_v3(peer: &mut Peer, user: &str, device: &str, caps: &[Capability]) {
    peer.send(&WireFrame::ClientHello {
        device_id: device.to_string(),
        protocol: wxlike_net::proto::PROTOCOL_V3,
        caps: caps_bits(caps),
    })
    .await;
    peer.send(&WireFrame::Hello {
        token: user.to_string(),
    })
    .await;
    let ack = peer.next().await.expect("hello ack");
    assert!(matches!(ack, WireFrame::HelloAck { .. }), "{ack:?}");
    let auth = peer.next().await.expect("v3 auth");
    match auth {
        WireFrame::Auth {
            user_id,
            device_id,
            version,
            ..
        } => {
            assert_eq!((user_id.as_str(), device_id.as_str()), (user, device));
            assert_eq!(version, wxlike_net::proto::PROTOCOL_V3);
        }
        other => panic!("expected the v3 Auth frame, got {other:?}"),
    }
}

async fn hub_with(limits: Limits, mailbox: bool) -> MqHub {
    let offline = MemoryOffline::new(500);
    hub_with_store(limits, mailbox, offline).await
}

async fn hub_with_store(limits: Limits, mailbox: bool, offline: Arc<MemoryOffline>) -> MqHub {
    run_mq_hub_with(
        "hub-v3",
        "127.0.0.1:0".parse().unwrap(),
        MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new()),
        MqHubOptions {
            auth: Some(Arc::new(StaticAuth)),
            offline,
            mailbox: mailbox.then(|| {
                Arc::new(wxlike_message::MessageStore::open(None).expect("mailbox"))
                    as Arc<dyn wxlike_message::MessageStorePort>
            }),
            limits,
            ..Default::default()
        },
    )
    .await
    .expect("hub")
}

async fn write_all_then_read(
    w: &mut DuplexStream,
    vectors: &[Vector],
    r: &mut DuplexStream,
) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for v in vectors {
        let bytes = v.frame.to_bytes().expect("encode");
        framing::write_frame(w, &bytes).await.expect("write");
        let read = framing::read_frame(r).await.expect("read");
        assert_eq!(read, bytes, "{}", v.name);
        out.push(read);
    }
    out
}

mod ack_resume;
mod lifecycle_routes;
mod limits_auth;
mod negotiation;
