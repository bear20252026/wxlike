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

mod types;
mod redact;
mod support;

// 子模块项先以私有 glob 进入本模块命名空间，供下方仍以 include! 拼装的业务碎片使用。
use types::*;
use redact::*;
use support::*;

// 对外公共 API 保持 core_bridge::* 路径不变（lib.rs / commands / 集成测试依赖）。
pub use types::{CoreError, CoreReply, CoreRequest};
pub(crate) use types::BridgeError;
pub use support::{
    BRIDGE_ERROR_CODE_META, EVENT_STREAM_ID, IMPLEMENTED_ACTIONS, STUBBED_ACTIONS, CoreState,
    forward_inbound, subscribe,
};
pub(crate) use support::{BridgeStateExt, install_send_dedupe_store, persist_scope_key};

// ===== 剩余业务域碎片（B2 全部转为标准 .rs 子模块并拆分大文件）=====
include!("dispatch.inc");
include!("identity.inc");
include!("messaging.inc");
include!("media.inc");
include!("relations.inc");
include!("wallet.inc");
include!("call.inc");
include!("video.inc");
include!("content.inc");
include!("files.inc");
include!("discover.inc");
include!("mini.inc");
include!("search.inc");
include!("prefs.inc");
include!("storage.inc");
include!("platform.inc");
include!("server.inc");
// 第九轮集成：domains/ 碎片（calls/commerce 无顶层对应，保留；identity/chat/content/discover/mini
// 已在 B1 与顶层同名域碎片物理合并，避免双套碎片）。
include!("domains/calls.inc");
include!("domains/commerce.inc");
// 桌面本地直连翻译（translate.local.* router + 7 个 handler）。
include!("translate_local.inc");
include!("tests.inc");
