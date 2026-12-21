//! 线协议信封类型（#685 起共享到 [`wxlike_wire`]）。
//!
//! 历史上 `Envelope` / `MsgBody` / `Receipt` / `MsgKind` 定义在本文件，浏览器侧
//! 另存一份逐字段镜像；#685 把纯 codec 数据模型收敛到 `wxlike-wire`（wasm32
//! 可用，浏览器以 `default-features = false` 依赖）。
//!
//! 本模块保留 `wxlike_core::types::*` 与 `wxlike_core::*` 的公开路径，全部
//! re-export 自 `wxlike_wire`，既有调用方（server / net / transport-client 等）
//! 无需改动；bincode 字段与变体顺序由共享 crate 单一维护。

pub use wxlike_wire::{
    custom_kind, json_bytes, now_ms, Envelope, MsgBody, MsgId, MsgKind, Receipt, NO_MSG_ID,
    PROTOCOL_VERSION,
};
