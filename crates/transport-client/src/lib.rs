//! wxlike 纯客户端传输层：QUIC/WebSocket 客户端连接、心跳、断线重连与帧编解码。
//!
//! 这个 crate 只服务端侧之外的客户端路径：严禁依赖 `axum` / `tower` /
//! 服务端存储（`wxlike-net` 的 hub 留在服务端）。共享协议帧类型来自
//! [`wxlike_wire`]；服务端 hub 在 `wxlike-net`。

pub mod avalanche;
pub mod client;
pub mod diag;
pub mod event;
pub mod eventsource;
pub mod heartbeat;
pub mod realtime;
pub mod transport;
pub mod ws;

// 共享协议类型与帧编解码继续从本 crate 可达，方便客户端调用方一处引入。
pub use wxlike_wire as wire;
pub use wxlike_wire::framing;

pub use client::Client;
pub use event::envelope_to_event;
pub use eventsource::{QuicEventSource, RealtimeEventSource};
pub use heartbeat::{HeartSample, Heartbeat, HeartbeatPolicy, HeartbeatStore, NetKind, NetProfile};
pub use realtime::{spawn_realtime, RealtimeConfig, RealtimeEvent, RealtimeHandle, RealtimeStatus};
pub use transport::{cert_fingerprint, connect_tofu, PinStoreError, TofuPins};
pub use ws::{ws_url, WsClient};
