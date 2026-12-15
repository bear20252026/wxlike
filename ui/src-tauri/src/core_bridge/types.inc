
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tauri::Manager as _;

use super::{AppState, Http, LocalStore};

/// 新 UI 的请求信封（core-contract.ts: ActionRequest）。
#[derive(Debug, Deserialize)]
pub struct CoreRequest {
    pub action_id: String,
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    #[serde(default)]
    pub params: Value,
}

/// 新 UI 的响应信封（core-contract.ts: ActionResponse）。
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum CoreReply {
    Ok { ok: bool, data: Value },
    Err { ok: bool, error: CoreError },
}

#[derive(Debug, serde::Serialize)]
pub struct CoreError {
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    pub request_id: String,
}

/// 桥内错误：显式带契约错误码；调用方直接构造对应变体（已移除 `From<String>`
/// 子串启发式），线协议码由 `contracts/error-codes.json` 经生成器产出的 `code()` 映射。
#[derive(Debug)]
pub(crate) enum BridgeError {
    Unauth(String),
    /// 服务端认得这个人，但这件事他不许做（403）。与 401 分开是契约要求的：
    /// 401 要重新登录，403 重新登录也没用（`core-contract.ts` 的 `ErrorCode`
    /// 本来就有 `FORBIDDEN` 这一档，桥一直没用过它）。
    Forbidden(String),
    /// 本地安全授权拒绝（如文件路径不在允许根/未授权）。线协议复用 `FORBIDDEN`
    /// 契约码（403 权限类），Rust 侧单独成变体以便与业务 Forbidden 区分、测试断言。
    Permission(String),
    Validation(String),
    Conflict(String),
    Confirmation(String),
    /// 429：限流。与 `OFFLINE` 同为可重试，但原因不同（服务端在挡，不是链路断）。
    RateLimited(String),
    NotImpl(String),
    Dependency(String),
    Offline(String),
    /// 本地资源不存在（如文件句柄过期/伪造、目标文件缺失）。线协议 `NOT_FOUND`。
    NotFound(String),
    /// 本地文件系统 IO 失败（打开/定位/读取/写入）。线协议 `IO_ERROR`；
    /// 禁止把 IO 错误映射成 `NOT_IMPLEMENTED`（那会把"读失败"谎报成"没实现"）。
    Io(String),
    /// 用户在原生对话框里取消（文件选择/保存）。契约错误码 CANCELLED。
    Cancelled(String),
    /// 桥托管状态尚未注册/就绪（早期启动路径、装配遗漏）。线协议 `NOT_READY`；
    /// 与 panic 不同：统一访问器 [`bridge_state`] 返回本错误，由命令面转
    /// 错误信封或后台线程退出，绝不 abort 进程（Q-26）。
    NotReady(String),
    Other(String),
    /// 业务域稳定错误码（如本地翻译 `TRANSLATION_*`）：线协议 `error.code`
    /// 原样透传该域码，**不退化成 `INTERNAL`**；`retryable` 由适配层按内核错误
    /// 分类给出（无网/超时/限流/上游 5xx 可重试，consent/取消/配置缺失不可重试）。
    Domain {
        code: &'static str,
        message: String,
        retryable: bool,
    },
}

