//! wxlike-net: QUIC long-connection transport, broadcast hub (legacy),
//! and MQ-routed hub for multi-node deployment.

pub mod auth;
pub mod avalanche;
pub mod client;
pub mod conn;
pub mod delivery;
pub mod diag;
pub mod framing;
pub mod heartbeat;
pub mod membership;
pub mod metrics;
pub mod mq_hub;
pub mod offline;
pub mod policy;
pub mod proto;
pub mod server;
pub mod transport;

// The wire types live in `wxlike-wire`; keep the old `wxlike_net::wire`
// path working for downstream crates and tests.
pub use wxlike_wire as wire;

pub use auth::{HubAuthenticator, HubIdentity, StaticAuth};
pub use client::Client;
pub use conn::PeerConn;
pub use delivery::{InflightLedger, Pending, MAX_INFLIGHT_PER_CONNECTION};
pub use membership::Membership;
pub use metrics::{prometheus_text, HubMetrics};
pub use mq_hub::{
    run_mq_hub, run_mq_hub_with, ConnId, HubHandle, HubLease, MqHub, MqHubOptions, OfflinePush,
    DEFAULT_CLAIM_IDLE_MS, DEFAULT_DEDUP_CAP,
};
pub use policy::{
    jittered_backoff, DeliveryPolicy, Limits, SendGate, TokenBucket, MAX_SEND_GATE_SLEEP_MS,
};
pub use proto::{
    caps_bits, caps_of, is_v3_control, parse_vectors_blob, vectors, vectors_blob, Capability,
    Negotiated, Vector, MIN_SUPPORTED, PROTOCOL_V3,
};
pub use server::run_hub;
pub use transport::{cert_fingerprint, connect_tofu, PinStoreError, TofuPins};
