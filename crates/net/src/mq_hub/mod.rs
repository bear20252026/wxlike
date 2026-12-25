//! MQ-routed hub: multi-node message routing, Rust port of box-im's design.
//!
//! Each hub:
//! - registers itself in the route table and consumes its own queue
//!   (`wxlike:msg:hub:{hub_id}`)
//! - binds connecting users (`user -> hub_id`)
//! - delivers locally when the recipient is here, otherwise publishes to the
//!   recipient hub's queue
//! - parks frames for recipients that are nowhere online (store-and-forward)
//!
//! Inbound rules (WP-03), applied in this order:
//! 1. **sender enforcement** — a frame may only claim the identity it said
//!    `Hello` with, so a client cannot forge someone else's recall (A3);
//! 2. **control frames** — receipts and recalls are routed but never stored as
//!    conversation content; a receipt goes back to the author of the message it
//!    acknowledges (recipients are deduplicated), and a recall is applied only
//!    when the store accepts it, so a forged one leaves no trace;
//! 3. **content dedup** — `msg_id` is checked against an in-hub LRU and, when a
//!    store is configured, against a UNIQUE index; a duplicate is dropped
//!    silently rather than reported as an error.

mod archive_dispatch;
mod archive_port;
mod delivery;
mod guards;
mod handshake;
mod hub;
mod model;
mod reject;
mod routing;
mod session;
mod state;
mod store_offload;
mod tasks;

#[cfg(test)]
mod fix653_tests;
#[cfg(test)]
mod tests;

// 显式门面：外部路径 `wxlike_net::mq_hub::X` 与 `wxlike_net::X` 保持不变。
// 子模块本身全部私有；内部项经 `pub(super)` 在 mq_hub 模块树内共享，不扩大到 crate。
pub use archive_port::{ArchiveWritePort, DeliveryOutboxPort};
pub use guards::QuoteReplayConflict;
pub use hub::{run_mq_hub, run_mq_hub_with, HubLease, MqHub};
pub use model::{ConnId, MqHubOptions, OfflinePush, DEFAULT_CLAIM_IDLE_MS, DEFAULT_DEDUP_CAP};
pub use reject::{InboundRejected, RejectKind};
pub use state::{dedup_len, HubHandle};
