//! 兼容重导出：线上 [`wxlike_core::Envelope`] → 规范 [`wxlike_types::EventEnvelope`]
//! 的唯一映射已随 #685 移到 `wxlike-transport-client::event`（实时事件流统一到
//! `wxlike_client_core::ports::EventSource` 端口，适配器见
//! [`wxlike_transport_client::RealtimeEventSource`] /
//! [`wxlike_transport_client::QuicEventSource`]）。
//!
//! 本模块保留 `wxlike_client_native::realtime::envelope_to_event` 路径，供
//! `ui/src-tauri` 等既有调用方继续使用，避免破坏性改动；新代码请直接用
//! `wxlike_transport_client::envelope_to_event`。

pub use wxlike_transport_client::event::{envelope_to_event, is_message_kind};
