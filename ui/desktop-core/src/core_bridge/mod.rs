//! G01-02：新 UI（apps/desktop-web，契约 v1）的宿主桥。
//!
//! 前端只发 `ActionRequest`（snake_case JSON）、监听 `core://event`；
//! 这里把 [`IMPLEMENTED_ACTIONS`] 列出的 action_id 映射到 [`AppState`] 的既有业务方法
//! （HTTP 控制面 + QUIC hub + 本地 SQLite 镜像库），**不引入第二套业务
//! 逻辑**——旧 UI 与新 UI 走同一个后端，行为不会分叉。
//!
//! 数据形状以 `apps/desktop-web/src/shell/models.ts` 与 fixture 适配器为
//! 参照（fixture 是新 UI 开发时的参照实现）；本文件里的映射函数负责把
//! 服务端/本地库的事件形状（render.rs 的 payload）转换成 UI 的
//! ChatMessage / Conversation / Contact。
//!
//! 事件：`emit_core` 以 EventEnvelope 形状发 `core://event`，同时把每条信封
//! 记进有界环形日志；收包泵（app_state::start_recv_pump）每条入站消息都会调
//! [`forward_inbound`] 同步转发一份。`core_subscribe` 带的游标即据此补发
//! （见 [`subscribe`] 的诚实边界：同进程能补，跨重启只报 gap）。
//!
//! 未实现的 action 返回 `NOT_IMPLEMENTED` 并注明原因——按"最新 UI 所有
//! 入口都能完成真实操作"的验收口径，宁可明确说没有，也不伪造成功。

// ===== Batch B1：基础设施层（types/redact/support）转为标准 Rust 子模块 =====
// 原 types.inc 顶部为整个 include! 命名空间提供的共享导入，上移到本模块。
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tauri::Manager as _;

use crate::{AppState, Http, LocalStore};

mod redact;
mod support;
mod types;

// 子模块项先以私有 glob 进入本模块命名空间，供下方仍以 include! 拼装的业务碎片使用。
use redact::*;
use support::*;
use types::*;

// 对外公共 API 保持 core_bridge::* 路径不变（lib.rs / commands / 集成测试依赖）。
pub(crate) use support::persist_scope_key;
pub use support::{
    emit_core, forward_inbound, subscribe, CoreState, BRIDGE_ERROR_CODE_META, EVENT_STREAM_ID,
    IMPLEMENTED_ACTIONS, STUBBED_ACTIONS,
};
pub use support::{install_send_dedupe_store, BridgeStateExt};
pub use types::BridgeError;
pub use types::{CoreError, CoreReply, CoreRequest};

// ===== Batch B2：业务域 .inc 全部转为标准 .rs 子模块 =====
mod call;
mod content;
mod discover;
mod dispatch;
mod domains;
mod files;
mod identity;
mod media;
mod messaging;
mod mini;
mod platform;
mod prefs;
mod relations;
mod search;
mod server;
mod storage;
mod translate_local;
mod video;

use call::*;
use content::*;
use discover::*;
use dispatch::*;
use domains::*;
use files::*;
use identity::*;
use media::*;
use messaging::*;
use mini::*;
use platform::*;
use prefs::*;
use relations::*;
use search::*;
use server::*;
use storage::*;
use translate_local::*;
use video::*;

// 对外公共 API（保持 core_bridge::* 路径不变，lib.rs / commands / 集成测试依赖）。
pub use dispatch::{capabilities, dispatch};
pub use messaging::{
    decide_http_idem_replay, messaging_effective_key, messaging_quic_fallback_msg_id,
    messaging_request_idempotency_key, messaging_send_rich_wire_body, messaging_send_wire_body,
    HttpIdemReplayDecision,
};
pub use platform::ensure_platform_caps;
pub use platform::window_save;

#[cfg(test)]
mod tests;
