//! support 基础设施子模块（Batch B1：由原 `support.inc` 按职责拆分为标准 Rust 模块）。
//!
//! 碎片间通过 `pub` 可见性在 `core_bridge` 模块内收口；对 `core_bridge`
//! 之外的公共 API 仍由 `core_bridge/mod.rs` 统一再导出，外部引用路径不变。

use super::*;

mod dedupe;
mod dedupe_store;
mod events;
mod http;
mod lock_gate;
mod params;
mod params_surface;
mod persist;
mod session;
mod state;
mod subscribe;

pub use dedupe::*;
pub use dedupe_store::*;
pub use events::*;
pub use http::*;
pub(crate) use lock_gate::*;
pub use params::*;
pub use params_surface::*;
pub use persist::*;
pub use session::*;
pub use state::*;
pub use subscribe::*;
