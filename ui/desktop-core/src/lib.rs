//! wxlike 桌面宿主核心：从 `ui/src-tauri` 迁出的客户端业务与 core bridge。
//!
//! `ui/src-tauri` 只保留窗口/托盘/菜单、`callrtc` 设备桥与薄 Tauri IPC；
//! `app_state`、`core_bridge`、本地存储与翻译状态统一在本 crate，由薄壳依赖。
//! 该 crate 位于 ui 独立 workspace 侧（根 workspace `exclude = ["ui"]`），避免
//! 把 Tauri 宿主依赖/既有桌面 lint 基线混入客户端原生 workspace。

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tauri::Manager as _;
use wxlike_core::custom_kind;
use wxlike_core::e2ee::{Crypto, DEVICE_KEY_BYTES};
use wxlike_core::{Envelope, MsgBody, MsgId};
use wxlike_transport_client::Client;

pub use wxlike_client::{direct_conv_id, Http};

mod app_state;
pub mod core_bridge;
mod render;
mod store;
pub mod translate_local;
mod util;

pub use app_state::AppState;
pub use core_bridge::CoreState;
pub use store::LocalStore;

/// 读本地库 kv（e2e/运维用：直接证明某键已持久化，不经 AppState）。
pub fn local_kv(path: &std::path::Path, key: &str) -> Option<String> {
    let store = store::LocalStore::open(path).ok()?;
    store.kv_get(key)
}
pub(crate) use render::*;
pub(crate) use store::*;
pub(crate) use util::*;

