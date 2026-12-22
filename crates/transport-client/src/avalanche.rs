//! 客户端防雪崩限流：实现已下沉到 [`wxlike_client_core::avalanche`]。
//!
//! 纯 std 实现（频率滑动窗口 + 流量漏桶 + 活跃态旁路）现在由 client-core 统一维护，
//! 原生与 wasm32 均可编译。本模块保留 `pub use` 兼容既有
//! `wxlike_transport_client::avalanche::*` 导入（桌面壳 `app_state/hub.rs` 等）。

pub use wxlike_client_core::avalanche::*;
