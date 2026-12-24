//! #684 3B-3f：discovery 域后端实现。
//!
//! - `pg`：持久事实（opt-in / blocklist / geo reports / contact QR 卡片），
//!   对应正式迁移 M038（`schema/proposals/G07/0002_discovery_facts.sql`）。
//! - `redis_backend`（`redis` feature）：短 TTL 临时态
//!   （nearby presence/限流、摇一摇、扫码 nonce、location_share 会话）。
//!
//! 端口 trait 定义在各域模块（`geo`/`matching`/`location_share`/`contact_qr`/`crypto`），
//! 域规则不直接绑定具体存储；内存实现保留在各域模块供单测与显式 dev/test fallback。

pub mod pg;

#[cfg(feature = "redis")]
pub mod redis_backend;

pub use pg::PgDiscoveryFactStore;

#[cfg(feature = "redis")]
pub use redis_backend::{
    RedisLocationShareStore, RedisNonceStore, RedisPresenceStore, RedisShakeStore,
};
