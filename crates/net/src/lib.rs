//! wxlike-net: 服务端 hub（QUIC/WS 传输承载、广播与 MQ 路由）。
//!
//! 纯客户端传输层（QUIC/WS 客户端、心跳、断线重连、诊断与风暴保护）已拆到
//! `wxlike-transport-client`；两端共享的协议帧在 `wxlike-wire`。

pub mod auth;
pub mod conn;
pub mod delivery;
pub mod membership;
pub mod metrics;
pub mod mq_hub;
pub mod offline;
pub mod offline_pg;
pub mod policy;
pub mod proto;
pub mod server;
pub mod transport;

// The wire types/framing live in `wxlike-wire`; keep the old
// `wxlike_net::wire` / `wxlike_net::framing` paths working for the server
// gateway and tests.
pub use wxlike_wire as wire;
pub use wxlike_wire::framing;

pub use auth::{HubAuthenticator, HubIdentity, StaticAuth};
pub use conn::PeerConn;
pub use delivery::{InflightLedger, Pending, MAX_INFLIGHT_PER_CONNECTION};
pub use membership::Membership;
pub use metrics::{prometheus_text, HubMetrics};
pub use mq_hub::{
    run_mq_hub, run_mq_hub_with, ArchiveWritePort, ConnId, DeliveryOutboxPort, HubHandle, HubLease,
    MqHub, MqHubOptions, OfflinePush, DEFAULT_CLAIM_IDLE_MS, DEFAULT_DEDUP_CAP,
};
pub use policy::{
    jittered_backoff, DeliveryPolicy, Limits, SendGate, TokenBucket, MAX_SEND_GATE_SLEEP_MS,
};
pub use proto::{
    caps_bits, caps_of, is_v3_control, parse_vectors_blob, vectors, vectors_blob, Capability,
    Negotiated, Vector, MIN_SUPPORTED, PROTOCOL_V3,
};
pub use server::run_hub;
pub use transport::{
    make_server_endpoint, make_server_endpoint_persistent, server_transport_config,
};
