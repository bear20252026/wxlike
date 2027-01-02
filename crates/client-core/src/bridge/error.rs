//! 桌面/壳桥内错误类型与契约错误码映射。
//!
//! 本模块是 UI 契约层错误信封：变体由调用方显式构造，线协议码（`code`）与
//! 可重试性/HTTP 状态元数据由 `contracts/error-codes.json` 经
//! `scripts/gen-contract.py` 生成，不在此手写子串启发式分类。

/// 桥内错误：显式带契约错误码；调用方直接构造对应变体，已移除 `From<String>`
/// 子串启发式。线协议码由 `contracts/error-codes.json` 经生成器产出的
/// [`BridgeError::code()`] 映射。
#[derive(Debug)]
pub enum BridgeError {
    /// 未认证（401）：需要重新登录。
    Unauth(String),
    /// 已认证但无权限（403）：重新登录也无效。
    Forbidden(String),
    /// 本地安全授权拒绝（路径越界/未授权）；线协议复用 `FORBIDDEN` 码。
    Permission(String),
    /// 入参/请求非法（400）。
    Validation(String),
    /// 状态冲突（409）。
    Conflict(String),
    /// 需要用户确认。
    Confirmation(String),
    /// 限流（429），可重试。
    RateLimited(String),
    /// 服务端明确未实现。
    NotImpl(String),
    /// 上游依赖不可用（5xx），可重试。
    Dependency(String),
    /// 传输层离线/不可达，可重试。
    Offline(String),
    /// 本地资源不存在（句柄过期/伪造、文件缺失）。
    NotFound(String),
    /// 本地文件系统 IO 失败。
    Io(String),
    /// 用户在原生对话框取消。
    Cancelled(String),
    /// 桥托管状态尚未注册/就绪（装配遗漏），不 panic。
    NotReady(String),
    /// 其它内部错误（线协议 `INTERNAL`）。
    Other(String),
    /// 业务域稳定错误码：原样透传域码，不退化成 `INTERNAL`；可重试性由适配层给出。
    Domain {
        /// 域契约错误码（`&'static str` 透传）。
        code: &'static str,
        /// 面向界面的消息。
        message: String,
        /// 是否可重试。
        retryable: bool,
    },
}

impl BridgeError {
    /// 线协议错误码（由 `contracts/error-codes.json` 生成，全覆盖枚举变体）。
    pub fn code(&self) -> &'static str {
        // @@gen:bridge-error-code BEGIN
        match self {
            BridgeError::Unauth(_) => "UNAUTHENTICATED",
            BridgeError::Forbidden(_) => "FORBIDDEN",
            BridgeError::Permission(_) => "FORBIDDEN",
            BridgeError::Validation(_) => "VALIDATION",
            BridgeError::Conflict(_) => "CONFLICT",
            BridgeError::Confirmation(_) => "REQUIRES_CONFIRMATION",
            BridgeError::RateLimited(_) => "RATE_LIMITED",
            BridgeError::Dependency(_) => "DEPENDENCY_UNAVAILABLE",
            BridgeError::NotImpl(_) => "NOT_IMPLEMENTED",
            BridgeError::Offline(_) => "OFFLINE",
            BridgeError::NotFound(_) => "NOT_FOUND",
            BridgeError::Io(_) => "IO_ERROR",
            BridgeError::Cancelled(_) => "CANCELLED",
            BridgeError::NotReady(_) => "NOT_READY",
            BridgeError::Other(_) => "INTERNAL",
            BridgeError::Domain { code, .. } => code,
        }
        // @@gen:bridge-error-code END
    }

    /// 面向界面的错误消息。
    pub fn message(&self) -> &str {
        match self {
            BridgeError::Unauth(m)
            | BridgeError::Forbidden(m)
            | BridgeError::Permission(m)
            | BridgeError::Validation(m)
            | BridgeError::Conflict(m)
            | BridgeError::Confirmation(m)
            | BridgeError::RateLimited(m)
            | BridgeError::NotImpl(m)
            | BridgeError::Dependency(m)
            | BridgeError::Offline(m)
            | BridgeError::NotFound(m)
            | BridgeError::Io(m)
            | BridgeError::Cancelled(m)
            | BridgeError::NotReady(m)
            | BridgeError::Other(m)
            | BridgeError::Domain { message: m, .. } => m,
        }
    }

    /// 是否可安全重试（离线/限流/域错误按适配层分类；其余不可重试）。
    pub fn retryable(&self) -> bool {
        match self {
            BridgeError::Offline(_) | BridgeError::RateLimited(_) => true,
            // 域错误的可重试性由适配层按内核错误分类显式给出。
            BridgeError::Domain { retryable, .. } => *retryable,
            _ => false,
        }
    }
}

/// 未类型化上游 `String` 错误的确定性兜底：一律映射为 [`BridgeError::Other`]
/// （线协议码 `INTERNAL`），原文保留在 message 中。不做子串启发式分类。
///
/// 保留本 impl 仅为让既有 `?` 站点编译；新代码应优先显式构造对应变体。
impl From<String> for BridgeError {
    fn from(message: String) -> Self {
        BridgeError::Other(message)
    }
}

// @@gen:error-code-meta BEGIN
// 由 scripts/gen-contract.py 从单一源生成，勿手改；改单一源后重跑本脚本。
const HTTP_STATUS_400: u16 = 400;
const HTTP_STATUS_401: u16 = 401;
const HTTP_STATUS_403: u16 = 403;
const HTTP_STATUS_404: u16 = 404;
const HTTP_STATUS_409: u16 = 409;
const HTTP_STATUS_429: u16 = 429;
const HTTP_STATUS_499: u16 = 499;
const HTTP_STATUS_500: u16 = 500;
const HTTP_STATUS_501: u16 = 501;
const HTTP_STATUS_502: u16 = 502;
const HTTP_STATUS_503: u16 = 503;
const HTTP_STATUS_504: u16 = 504;
/// 错误码元数据（retriable/http_status），单一源 contracts/error-codes.json。
pub const BRIDGE_ERROR_CODE_META: &[(&str, bool, u16)] = &[
    ("UNAUTHENTICATED", false, HTTP_STATUS_401),
    ("FORBIDDEN", false, HTTP_STATUS_403),
    ("VALIDATION", false, HTTP_STATUS_400),
    ("CONFLICT", false, HTTP_STATUS_409),
    ("REQUIRES_CONFIRMATION", false, HTTP_STATUS_409),
    ("RATE_LIMITED", true, HTTP_STATUS_429),
    ("DEPENDENCY_UNAVAILABLE", true, HTTP_STATUS_503),
    ("NOT_IMPLEMENTED", false, HTTP_STATUS_501),
    ("OFFLINE", true, HTTP_STATUS_503),
    ("NOT_FOUND", false, HTTP_STATUS_404),
    ("IO_ERROR", false, HTTP_STATUS_500),
    ("CANCELLED", false, HTTP_STATUS_499),
    ("NOT_READY", false, HTTP_STATUS_503),
    ("INTERNAL", false, HTTP_STATUS_500),
    ("TRANSLATION_CONSENT_REQUIRED", false, HTTP_STATUS_403),
    ("TRANSLATION_RATE_LIMITED", true, HTTP_STATUS_429),
    ("TRANSLATION_INVALID_ARGUMENT", false, HTTP_STATUS_400),
    ("TRANSLATION_TIMEOUT", true, HTTP_STATUS_504),
    ("TRANSLATION_CANCELLED", false, HTTP_STATUS_499),
    ("TRANSLATION_NO_NETWORK", true, HTTP_STATUS_503),
    ("TRANSLATION_UPSTREAM_RATE_LIMITED", true, HTTP_STATUS_429),
    ("TRANSLATION_UPSTREAM_UNAVAILABLE", true, HTTP_STATUS_503),
    ("TRANSLATION_UNAUTHORIZED", false, HTTP_STATUS_401),
    ("TRANSLATION_BAD_RESPONSE", false, HTTP_STATUS_502),
    ("TRANSLATION_DISABLED", false, HTTP_STATUS_503),
    (
        "TRANSLATION_SERVER_PROXY_UNCONFIGURED",
        false,
        HTTP_STATUS_503,
    ),
    ("TRANSLATION_INTERNAL", false, HTTP_STATUS_500),
];
// @@gen:error-code-meta END
