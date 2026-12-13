//! 客户端直连模式（`local_direct`）/ 服务端代理回退（`server_proxy`）/ 关闭（`off`）。
//!
//! # 架构口径（第二轮任务，优先级高于旧的服务端代理收尾）
//!
//! * **`local_direct`（默认）**：安装包内客户端在 App 进程内（Android 经 FFI/Rust、
//!   Windows 经 Tauri Rust command）直接 HTTPS 调用腾讯混元，**不经过 WxLike 服务器**。
//!   复用 [`crate::hunyuan::HunyuanProvider`] 这唯一一套翻译实现；FFI/JS/Kotlin 都不接触
//!   匿名 token——token 只存在于 Rust 内存（`HunyuanProvider` 的 `Arc<Mutex<Option<AuthCache>>>`），
//!   不落盘、不打日志、不进 crash 报告。
//! * **`server_proxy`（可选回退/企业模式）**：客户端改走我们自己的服务端
//!   `POST /api/v1/translation`（`server/src/ai_mount.rs` 保留，不删除）。服务端仍用同一个
//!   `HunyuanProvider` 调混元；此模式下客户端不持有混元 token。
//! * **`off`**：完全关闭翻译能力，调用返回 [`DirectErrorCode::Disabled`]，不发任何请求。
//!
//! # 直连的安全与诚实错误
//!
//! * 仅 HTTPS（混元基址是常量 `https://translate.hunyuan.tencent.com`，见
//!   [`crate::hunyuan::DEFAULT_BASE_URL`]）；`server_proxy` 的基址是我方服务器，允许本地
//!   开发用 http://localhost，但生产必须 https。
//! * 本地保留 **consent 前置**（[`LocalConsent`]）与**简单滑动窗口限流**
//!   （[`LocalRateLimiter`]，默认 30 次/分钟/进程），防止误触上游 429。
//! * 加载中/超时/取消/无网络/上游 503/429 都映射成可区分的 [`DirectErrorCode`]；
//!   **禁止样例译文兜底、禁止空串假成功、禁止把无网络降级成成功**。
//!
//! # 异步边界
//!
//! 本模块全部是**同步** API：`HunyuanProvider::translate_blocking` 直接在调用线程做阻塞 IO。
//! * Android UniFFI 导出同步方法，Kotlin 侧必须在 `Dispatchers.IO` 调用（见
//!   `apps/mobile-android/.../data/TranslationDirectClient.kt`），不阻塞 UI 主线程。
//! * Windows Tauri command 是 async，内部用 `tauri::async_runtime::spawn_blocking` 调本模块。
//! * 服务端 async 编排（`TranslationService`）经 `TranslationProvider::translate` 的
//!   `tokio::task::spawn_blocking` 调同一内核。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::hunyuan::{
    HttpTransport, HunyuanError, HunyuanFailure, HunyuanProvider, TransportErrorKind,
    UreqTransport, MAX_CHARS,
};

/// 客户端翻译模式。默认 [`TranslationMode::LocalDirect`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationMode {
    /// 客户端进程内直连混元（默认链路）。
    LocalDirect,
    /// 经 WxLike 服务端代理（可选回退/企业模式）。
    ServerProxy,
    /// 关闭翻译。
    Off,
}

impl TranslationMode {
    /// 显式默认值：`local_direct`。
    pub const DEFAULT: Self = Self::LocalDirect;

    /// 解析模式字符串（大小写/常见别名不敏感）。未知值返回 `None`，由调用方决定默认。
    pub fn parse(input: &str) -> Option<Self> {
        let normalized = input.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "local_direct" | "local-direct" | "localdirect" | "local" | "direct" | "client" => {
                Some(Self::LocalDirect)
            }
            "server_proxy" | "server-proxy" | "serverproxy" | "server" | "proxy" | "cloud" => {
                Some(Self::ServerProxy)
            }
            "off" | "disabled" | "disable" | "none" | "0" | "false" | "no" => Some(Self::Off),
            _ => None,
        }
    }

    /// 稳定的线协议字符串（设置页/FFI/日志统一用它）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalDirect => "local_direct",
            Self::ServerProxy => "server_proxy",
            Self::Off => "off",
        }
    }

    /// 从环境变量 `WXLIKE_TRANSLATION_MODE` 读取；未设置或无法识别时回到默认 `local_direct`。
    ///
    /// 注意：服务端 `server/src/ai_mount.rs` 另用 `WXLIKE_TRANSLATION_PROVIDER=off` 控制
    /// **服务端装配**，与本客户端模式开关是两个层面；客户端默认直连不依赖服务端开关。
    pub fn from_env() -> Self {
        match std::env::var("WXLIKE_TRANSLATION_MODE") {
            Ok(raw) => Self::parse(&raw).unwrap_or(Self::DEFAULT),
            Err(_) => Self::DEFAULT,
        }
    }

    /// 是否启用翻译（`off` 为 false）。
    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

impl Default for TranslationMode {
    fn default() -> Self {
        Self::DEFAULT
    }
}

// ---------------------------------------------------------------------------
// 本地 consent（前置授权）
// ---------------------------------------------------------------------------

/// consent 状态快照（不携带任何原文/译文/token）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ConsentStatus {
    pub granted: bool,
    /// 授权到期的 Unix 毫秒时间戳；未授权为 0。
    pub expires_at_ms: i64,
}

/// consent 持久化端口。默认实现 [`MemoryConsentStore`] 只在进程内存；
/// Android/Windows 可在 UI 层把“已同意”布尔存进各自设置存储，并在启动时
/// 调 [`LocalConsent::grant_at`] 重新授予（token 仍只在内存，consent 布尔可持久化）。
pub trait ConsentStore: Send + Sync {
    fn load_expires_at_ms(&self) -> Option<i64>;
    fn save_expires_at_ms(&self, expires_at_ms: i64) -> Result<(), DirectTranslationError>;
    fn clear(&self) -> Result<(), DirectTranslationError>;
}

/// 进程内 consent 存储（默认）。
#[derive(Default)]
pub struct MemoryConsentStore {
    expires_at_ms: Mutex<Option<i64>>,
}

impl ConsentStore for MemoryConsentStore {
    fn load_expires_at_ms(&self) -> Option<i64> {
        self.expires_at_ms.lock().ok().and_then(|g| *g)
    }
    fn save_expires_at_ms(&self, expires_at_ms: i64) -> Result<(), DirectTranslationError> {
        self.expires_at_ms
            .lock()
            .map(|mut g| *g = Some(expires_at_ms))
            .map_err(|_| DirectTranslationError::internal("consent store lock poisoned"))
    }
    fn clear(&self) -> Result<(), DirectTranslationError> {
        self.expires_at_ms
            .lock()
            .map(|mut g| *g = None)
            .map_err(|_| DirectTranslationError::internal("consent store lock poisoned"))
    }
}

/// 客户端本地 consent 闸门：授权有 TTL，到期需重新确认。
pub struct LocalConsent {
    store: Arc<dyn ConsentStore>,
    default_ttl_ms: i64,
}

impl LocalConsent {
    pub fn new(store: Arc<dyn ConsentStore>, default_ttl_ms: i64) -> Self {
        Self {
            store,
            default_ttl_ms: default_ttl_ms.max(1),
        }
    }

    /// 授予 consent，返回到期时间戳（毫秒）。`ttl_ms=None` 用默认 TTL。
    pub fn grant_at(
        &self,
        now_ms: i64,
        ttl_ms: Option<i64>,
    ) -> Result<i64, DirectTranslationError> {
        let ttl = ttl_ms.unwrap_or(self.default_ttl_ms).max(1);
        let expires_at_ms = now_ms.saturating_add(ttl);
        self.store.save_expires_at_ms(expires_at_ms)?;
        Ok(expires_at_ms)
    }

    /// 撤回 consent（同时清掉本地授权痕迹；译文从不持久化，无需额外删除）。
    pub fn revoke(&self) -> Result<(), DirectTranslationError> {
        self.store.clear()
    }

    pub fn status_at(&self, now_ms: i64) -> ConsentStatus {
        match self.store.load_expires_at_ms() {
            Some(expires_at_ms) if expires_at_ms > now_ms => ConsentStatus {
                granted: true,
                expires_at_ms,
            },
            Some(expires_at_ms) => ConsentStatus {
                granted: false,
                expires_at_ms,
            },
            None => ConsentStatus {
                granted: false,
                expires_at_ms: 0,
            },
        }
    }

    /// 翻译前闸门：未授权/已过期返回 [`DirectErrorCode::ConsentRequired`]，不发任何网络请求。
    pub fn check_at(&self, now_ms: i64) -> Result<(), DirectTranslationError> {
        if self.status_at(now_ms).granted {
            Ok(())
        } else {
            Err(DirectTranslationError::new(
                DirectErrorCode::ConsentRequired,
                "local translation consent required",
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// 本地简单限流（滑动窗口，防误触上游 429）
// ---------------------------------------------------------------------------

/// 进程内滑动窗口限流器。默认 30 次/分钟；窗口与上限可配，测试注入 `now_ms`。
pub struct LocalRateLimiter {
    max_per_window: u32,
    window_ms: i64,
    hits: Mutex<VecDeque<i64>>,
}

impl LocalRateLimiter {
    pub fn new(max_per_window: u32, window_ms: i64) -> Self {
        Self {
            max_per_window: max_per_window.max(1),
            window_ms: window_ms.max(1),
            hits: Mutex::new(VecDeque::new()),
        }
    }

    /// 记录一次请求；超过窗口上限返回 [`DirectErrorCode::RateLimited`]。
    pub fn check_at(&self, now_ms: i64) -> Result<(), DirectTranslationError> {
        let mut hits = self
            .hits
            .lock()
            .map_err(|_| DirectTranslationError::internal("rate limiter lock poisoned"))?;
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while hits.front().is_some_and(|ts| *ts <= cutoff) {
            hits.pop_front();
        }
        if hits.len() >= self.max_per_window as usize {
            return Err(DirectTranslationError::new(
                DirectErrorCode::RateLimited,
                "local translation rate limit exceeded",
            ));
        }
        hits.push_back(now_ms);
        Ok(())
    }

    /// 当前窗口内剩余配额（测试/UI 展示用）。
    pub fn remaining_at(&self, now_ms: i64) -> u32 {
        let mut hits = match self.hits.lock() {
            Ok(g) => g,
            Err(_) => return 0,
        };
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while hits.front().is_some_and(|ts| *ts <= cutoff) {
            hits.pop_front();
        }
        self.max_per_window.saturating_sub(hits.len() as u32)
    }

    pub fn reset(&self) {
        if let Ok(mut hits) = self.hits.lock() {
            hits.clear();
        }
    }
}

// ---------------------------------------------------------------------------
// 可区分错误
// ---------------------------------------------------------------------------

/// 客户端翻译错误码。稳定字符串用于 FFI/TS/Kotlin 分支与报告；`user_message`
/// 是静态中文文案，**不含原文/译文/token/URL**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectErrorCode {
    /// 本地未授权或授权过期（403 语义）。
    ConsentRequired,
    /// 本地限流触发（429 语义，客户端自身防误触）。
    RateLimited,
    /// 入参非法（空文本/超长/缺目标语言）。
    InvalidArgument,
    /// 上游/请求超时（504 语义）。
    Timeout,
    /// 用户取消（409 语义，协作式：阶段边界检查）。
    Cancelled,
    /// 无网络/DNS/连接失败（诚实“无网络”，不做离线兜底）。
    NoNetwork,
    /// 上游混元返回 429（客户端 IP 直接受上游限流）。
    UpstreamRateLimited,
    /// 上游 5xx / 空结果 / 内容过滤（503 语义）。
    UpstreamUnavailable,
    /// 上游鉴权失败（重登一次后仍被拒，401 语义）。
    Unauthorized,
    /// 上游响应无法解析。
    BadResponse,
    /// 模式为 off。
    Disabled,
    /// server_proxy 模式但未配置我方服务器地址。
    ServerProxyUnconfigured,
    /// 客户端内部状态错误（锁中毒等）。
    Internal,
}

impl DirectErrorCode {
    /// 稳定机器码（FFI/TS/Kotlin 据此分支）。
    pub fn code(self) -> &'static str {
        match self {
            Self::ConsentRequired => "TRANSLATION_CONSENT_REQUIRED",
            Self::RateLimited => "TRANSLATION_RATE_LIMITED",
            Self::InvalidArgument => "TRANSLATION_INVALID_ARGUMENT",
            Self::Timeout => "TRANSLATION_TIMEOUT",
            Self::Cancelled => "TRANSLATION_CANCELLED",
            Self::NoNetwork => "TRANSLATION_NO_NETWORK",
            Self::UpstreamRateLimited => "TRANSLATION_UPSTREAM_RATE_LIMITED",
            Self::UpstreamUnavailable => "TRANSLATION_UPSTREAM_UNAVAILABLE",
            Self::Unauthorized => "TRANSLATION_UNAUTHORIZED",
            Self::BadResponse => "TRANSLATION_BAD_RESPONSE",
            Self::Disabled => "TRANSLATION_DISABLED",
            Self::ServerProxyUnconfigured => "TRANSLATION_SERVER_PROXY_UNCONFIGURED",
            Self::Internal => "TRANSLATION_INTERNAL",
        }
    }

    /// 用户可见的静态中文提示（不回显任何正文/凭据）。
    pub fn user_message(self) -> &'static str {
        match self {
            Self::ConsentRequired => "请先同意翻译上传授权后再使用翻译。",
            Self::RateLimited => "操作过于频繁，请稍后再试（本地限流）。",
            Self::InvalidArgument => "翻译内容为空或超出长度限制。",
            Self::Timeout => "翻译请求超时，请检查网络后重试。",
            Self::Cancelled => "翻译已取消。",
            Self::NoNetwork => "当前无网络连接，翻译需要联网，暂不可用。",
            Self::UpstreamRateLimited => "翻译服务繁忙（上游限流），请稍后再试。",
            Self::UpstreamUnavailable => "翻译服务暂时不可用，请稍后重试。",
            Self::Unauthorized => "翻译服务鉴权失败，请稍后重试。",
            Self::BadResponse => "翻译服务返回了无法识别的结果。",
            Self::Disabled => "翻译功能已关闭。",
            Self::ServerProxyUnconfigured => "服务端代理模式未配置服务器地址。",
            Self::Internal => "翻译客户端内部错误。",
        }
    }

    /// 把服务端 `server/src/ai_mount.rs` 的错误码映射到客户端错误码。
    pub fn from_server_code(code: &str) -> Option<Self> {
        Some(match code {
            "CONSENT_REQUIRED" => Self::ConsentRequired,
            "RATE_LIMITED" => Self::RateLimited,
            "INVALID_ARGUMENT" => Self::InvalidArgument,
            "UNAUTHORIZED" => Self::Unauthorized,
            "TIMEOUT" => Self::Timeout,
            "CANCELLED" => Self::Cancelled,
            "DEPENDENCY_UNAVAILABLE" => Self::UpstreamUnavailable,
            _ => return None,
        })
    }
}

/// 客户端翻译错误。`message` 为静态分类文案（最多带 HTTP 状态码），不含正文/token。
#[derive(Debug, Clone)]
pub struct DirectTranslationError {
    code: DirectErrorCode,
    message: String,
}

impl DirectTranslationError {
    pub fn new(code: DirectErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(DirectErrorCode::Internal, message)
    }

    pub fn code(&self) -> &'static str {
        self.code.code()
    }

    pub fn code_enum(&self) -> DirectErrorCode {
        self.code
    }

    pub fn user_message(&self) -> &'static str {
        self.code.user_message()
    }

    pub fn detail(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for DirectTranslationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.code(), self.message)
    }
}

impl std::error::Error for DirectTranslationError {}

/// 把混元供应商内部错误映射成客户端可区分错误（保留 429/5xx/超时/无网/鉴权粒度）。
impl From<HunyuanError> for DirectTranslationError {
    fn from(error: HunyuanError) -> Self {
        let code = match error.kind() {
            HunyuanFailure::Transport => DirectErrorCode::NoNetwork,
            HunyuanFailure::Timeout => DirectErrorCode::Timeout,
            HunyuanFailure::Auth => DirectErrorCode::Unauthorized,
            HunyuanFailure::RateLimited => DirectErrorCode::UpstreamRateLimited,
            HunyuanFailure::UpstreamBadGateway => DirectErrorCode::UpstreamUnavailable,
            HunyuanFailure::BadResponse => DirectErrorCode::BadResponse,
            HunyuanFailure::UnknownLanguage
            | HunyuanFailure::TooLong
            | HunyuanFailure::EmptyInput => DirectErrorCode::InvalidArgument,
            HunyuanFailure::EmptyResult | HunyuanFailure::ContentBlocked => {
                DirectErrorCode::UpstreamUnavailable
            }
            HunyuanFailure::Internal => DirectErrorCode::Internal,
        };
        DirectTranslationError::new(code, error.message())
    }
}

// ---------------------------------------------------------------------------
// 结果与请求
// ---------------------------------------------------------------------------

/// 客户端翻译结果。`mode` 标明本次实际走的链路，便于 UI/报告核对。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectTranslation {
    pub text: String,
    pub source_language: String,
    pub target_language: String,
    pub confidence: f32,
    pub provider: String,
    pub mode: TranslationMode,
}

/// 翻译请求。`source=None` 表示自动检测源语言。
#[derive(Debug, Clone, Default)]
pub struct DirectTranslateRequest {
    pub text: String,
    pub source: Option<String>,
    pub target: String,
}

/// 客户端配置（consent TTL、本地限流、超时、可选服务端代理地址）。
#[derive(Debug, Clone)]
pub struct DirectClientConfig {
    pub consent_ttl_ms: i64,
    pub rate_per_minute: u32,
    pub rate_window_ms: i64,
    pub timeout_ms: u64,
    pub server_url: Option<String>,
}

impl Default for DirectClientConfig {
    fn default() -> Self {
        Self {
            consent_ttl_ms: 10 * 60 * 1000,
            // 客户端直连受上游按 IP 限流；默认保守 30 次/分钟，防误触 429。
            rate_per_minute: 30,
            rate_window_ms: 60_000,
            timeout_ms: 60_000,
            server_url: None,
        }
    }
}

// ---------------------------------------------------------------------------
// server_proxy 回退客户端（客户端 → 我方服务端，不接触混元 token）
// ---------------------------------------------------------------------------

/// 经我方服务端代理翻译的薄客户端（`server_proxy` 模式）。
///
/// 复用同一个同步 [`HttpTransport`] 抽象；生产用 [`UreqTransport`]，测试注入 fake。
/// 它只与 WxLike 服务器通信，请求体不含混元凭据。
pub struct ServerProxyClient<T: HttpTransport = UreqTransport> {
    base_url: String,
    transport: T,
}

impl<T: HttpTransport> ServerProxyClient<T> {
    pub fn new(base_url: impl Into<String>, transport: T) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            transport,
        }
    }

    pub fn translate(
        &self,
        request: &DirectTranslateRequest,
    ) -> Result<DirectTranslation, DirectTranslationError> {
        let body = serde_json::json!({
            "text": request.text,
            "source": request.source,
            "target": request.target,
        })
        .to_string();
        let headers = [
            ("content-type", "application/json".to_string()),
            ("accept", "application/json".to_string()),
        ];
        let response = self
            .transport
            .post_json(
                &format!("{}/api/v1/translation", self.base_url),
                &headers,
                body.as_bytes(),
                Duration::from_secs(60),
            )
            .map_err(|error| match error.kind {
                TransportErrorKind::Timeout => {
                    DirectTranslationError::new(DirectErrorCode::Timeout, "server proxy timed out")
                }
                TransportErrorKind::Connect => DirectTranslationError::new(
                    DirectErrorCode::NoNetwork,
                    "server proxy connect failed",
                ),
            })?;

        if !(200..300).contains(&response.status) {
            return Err(map_proxy_error(response.status, &response.body));
        }

        let value: serde_json::Value = serde_json::from_slice(&response.body).map_err(|_| {
            DirectTranslationError::new(DirectErrorCode::BadResponse, "server proxy bad json")
        })?;
        let text = value
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if text.trim().is_empty() {
            // 服务端成功体却没有译文：绝不拿空串冒充成功。
            return Err(DirectTranslationError::new(
                DirectErrorCode::BadResponse,
                "server proxy returned empty translation",
            ));
        }
        Ok(DirectTranslation {
            text,
            source_language: value
                .get("source_language")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string(),
            target_language: value
                .get("target_language")
                .and_then(|v| v.as_str())
                .unwrap_or(&request.target)
                .to_string(),
            confidence: value
                .get("confidence")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0) as f32,
            provider: value
                .get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("server_proxy")
                .to_string(),
            mode: TranslationMode::ServerProxy,
        })
    }
}

fn map_proxy_error(status: u16, body: &[u8]) -> DirectTranslationError {
    let server_code = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string));
    let mapped = server_code
        .as_deref()
        .and_then(DirectErrorCode::from_server_code);
    let fallback = match status {
        403 => DirectErrorCode::ConsentRequired,
        429 => DirectErrorCode::RateLimited,
        400 => DirectErrorCode::InvalidArgument,
        401 => DirectErrorCode::Unauthorized,
        504 => DirectErrorCode::Timeout,
        409 => DirectErrorCode::Cancelled,
        503 => DirectErrorCode::UpstreamUnavailable,
        _ => DirectErrorCode::UpstreamUnavailable,
    };
    let code = mapped.unwrap_or(fallback);
    DirectTranslationError::new(code, format!("server proxy status {status}"))
}

// ---------------------------------------------------------------------------
// 客户端门面：模式 + consent + 本地限流 + 直连/代理路由
// ---------------------------------------------------------------------------

/// 客户端翻译门面（`Send + Sync`，可放进 FFI 对象 / Tauri State）。
///
/// 直连与代理只是不同调用位置：`local_direct` 调 [`HunyuanProvider::translate_blocking`]
/// （同一套混元实现），`server_proxy` 调 [`ServerProxyClient`]。
pub struct DirectTranslationClient<T: HttpTransport = UreqTransport> {
    mode: Mutex<TranslationMode>,
    provider: HunyuanProvider<T>,
    consent: LocalConsent,
    limiter: LocalRateLimiter,
    server_url: Mutex<Option<String>>,
    proxy: Mutex<Option<ServerProxyClient<T>>>,
    cancel: Arc<AtomicBool>,
    #[allow(dead_code)]
    config: DirectClientConfig,
}

impl DirectTranslationClient<UreqTransport> {
    /// 生产构造：默认 `local_direct` + 生产 ureq 传输 + 默认配置。
    pub fn new(mode: TranslationMode) -> Self {
        Self::with_config(mode, DirectClientConfig::default())
    }

    /// 生产构造（可配 consent TTL/限流/超时/代理地址）。
    pub fn with_config(mode: TranslationMode, config: DirectClientConfig) -> Self {
        let provider =
            HunyuanProvider::new().with_timeout(Duration::from_millis(config.timeout_ms.max(1)));
        let consent = LocalConsent::new(
            Arc::new(MemoryConsentStore::default()),
            config.consent_ttl_ms,
        );
        let limiter = LocalRateLimiter::new(config.rate_per_minute, config.rate_window_ms);
        let proxy = config
            .server_url
            .as_ref()
            .map(|url| ServerProxyClient::new(url.clone(), UreqTransport));
        Self {
            mode: Mutex::new(mode),
            provider,
            consent,
            limiter,
            server_url: Mutex::new(config.server_url.clone()),
            proxy: Mutex::new(proxy),
            cancel: Arc::new(AtomicBool::new(false)),
            config,
        }
    }

    /// 配置我方服务端代理地址（`server_proxy` 模式使用）。生产传输。
    pub fn set_server_url(&self, url: String) -> Result<(), DirectTranslationError> {
        validate_server_url(&url)?;
        *self
            .server_url
            .lock()
            .map_err(|_| DirectTranslationError::internal("server url lock poisoned"))? =
            Some(url.clone());
        *self
            .proxy
            .lock()
            .map_err(|_| DirectTranslationError::internal("proxy lock poisoned"))? =
            Some(ServerProxyClient::new(url, UreqTransport));
        Ok(())
    }
}

impl<T: HttpTransport> DirectTranslationClient<T> {
    /// 测试/注入构造：指定传输（离线 fake）与配置。
    pub fn with_transport(mode: TranslationMode, transport: T, config: DirectClientConfig) -> Self {
        let provider = HunyuanProvider::with_transport(transport)
            .with_timeout(Duration::from_millis(config.timeout_ms.max(1)));
        let consent = LocalConsent::new(
            Arc::new(MemoryConsentStore::default()),
            config.consent_ttl_ms,
        );
        let limiter = LocalRateLimiter::new(config.rate_per_minute, config.rate_window_ms);
        Self {
            mode: Mutex::new(mode),
            provider,
            consent,
            limiter,
            server_url: Mutex::new(config.server_url.clone()),
            proxy: Mutex::new(None),
            cancel: Arc::new(AtomicBool::new(false)),
            config,
        }
    }

    /// 注入服务端代理客户端（离线测试 `server_proxy` 模式）。
    pub fn set_server_proxy(&self, proxy: ServerProxyClient<T>) {
        if let Ok(mut guard) = self.proxy.lock() {
            *guard = Some(proxy);
        }
    }

    pub fn mode(&self) -> TranslationMode {
        self.mode.lock().map(|g| *g).unwrap_or_default()
    }

    /// 切换模式（显式、可读）。切到 `server_proxy` 但未配置地址时，翻译会诚实报
    /// [`DirectErrorCode::ServerProxyUnconfigured`]，不会静默回退直连或假成功。
    pub fn set_mode(&self, mode: TranslationMode) {
        if let Ok(mut guard) = self.mode.lock() {
            *guard = mode;
        }
    }

    pub fn server_url(&self) -> Option<String> {
        self.server_url.lock().ok().and_then(|g| g.clone())
    }

    pub fn grant_consent(
        &self,
        now_ms: i64,
        ttl_ms: Option<i64>,
    ) -> Result<i64, DirectTranslationError> {
        self.consent.grant_at(now_ms, ttl_ms)
    }

    pub fn revoke_consent(&self) -> Result<(), DirectTranslationError> {
        self.consent.revoke()
    }

    pub fn consent_status(&self, now_ms: i64) -> ConsentStatus {
        self.consent.status_at(now_ms)
    }

    /// 协作式取消：在阶段边界（发请求前、直连返回后）生效；进行中的阻塞 HTTP 由超时兜底。
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn reset_cancel(&self) {
        self.cancel.store(false, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// 用系统时钟的便捷入口（FFI/Tauri 生产调用）。
    pub fn translate_now(
        &self,
        request: DirectTranslateRequest,
    ) -> Result<DirectTranslation, DirectTranslationError> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.translate(request, now_ms)
    }

    /// 翻译主入口（同步）。`now_ms` 注入便于离线测试。
    pub fn translate(
        &self,
        request: DirectTranslateRequest,
        now_ms: i64,
    ) -> Result<DirectTranslation, DirectTranslationError> {
        let mode = self.mode();
        if mode == TranslationMode::Off {
            return Err(DirectTranslationError::new(
                DirectErrorCode::Disabled,
                "translation mode is off",
            ));
        }

        // 1) 入参校验（不发请求）。
        if request.text.trim().is_empty() {
            return Err(DirectTranslationError::new(
                DirectErrorCode::InvalidArgument,
                "empty translation text",
            ));
        }
        if request.text.chars().count() > MAX_CHARS {
            return Err(DirectTranslationError::new(
                DirectErrorCode::InvalidArgument,
                "text exceeds 10000 characters",
            ));
        }
        if request.target.trim().is_empty() {
            return Err(DirectTranslationError::new(
                DirectErrorCode::InvalidArgument,
                "missing target language",
            ));
        }

        // 2) 本地 consent 前置（先于任何网络）。
        self.consent.check_at(now_ms)?;

        // 3) 本地简单限流（防误触上游 429）。
        self.limiter.check_at(now_ms)?;

        // 4) 取消检查（发请求前）。
        if self.cancel.load(Ordering::SeqCst) {
            return Err(DirectTranslationError::new(
                DirectErrorCode::Cancelled,
                "translation cancelled before request",
            ));
        }

        match mode {
            TranslationMode::LocalDirect => {
                let translation = self
                    .provider
                    .translate_blocking(&request.text, request.source.as_deref(), &request.target)
                    .map_err(DirectTranslationError::from)?;
                // 阻塞调用返回后若已被取消，不把结果当成功返回。
                if self.cancel.load(Ordering::SeqCst) {
                    return Err(DirectTranslationError::new(
                        DirectErrorCode::Cancelled,
                        "translation cancelled after request",
                    ));
                }
                Ok(DirectTranslation {
                    text: translation.text,
                    source_language: translation.source_language,
                    target_language: translation.target_language,
                    confidence: translation.confidence,
                    provider: translation.provider,
                    mode: TranslationMode::LocalDirect,
                })
            }
            TranslationMode::ServerProxy => {
                let proxy = self
                    .proxy
                    .lock()
                    .map_err(|_| DirectTranslationError::internal("proxy lock poisoned"))?;
                let proxy = proxy.as_ref().ok_or_else(|| {
                    DirectTranslationError::new(
                        DirectErrorCode::ServerProxyUnconfigured,
                        "server_proxy mode requires WXLIKE_TRANSLATION_SERVER_URL",
                    )
                })?;
                proxy.translate(&request)
            }
            TranslationMode::Off => unreachable!("off handled above"),
        }
    }
}

fn validate_server_url(url: &str) -> Result<(), DirectTranslationError> {
    let lower = url.trim().to_ascii_lowercase();
    if (lower.starts_with("https://") || lower.starts_with("http://"))
        && url.trim().len() > "https://".len()
    {
        return Ok(());
    }
    Err(DirectTranslationError::new(
        DirectErrorCode::InvalidArgument,
        "server url must be http(s)://host",
    ))
}

// ---------------------------------------------------------------------------
// 离线测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hunyuan::{HttpResponse, TransportError};

    /// 脚本化传输：内部用 `Arc<Mutex<_>>`，克隆句柄共享同一份请求记录，
    /// 这样把 transport move 进 client 后，测试仍可经克隆句柄断言请求体。
    #[derive(Clone, Default)]
    struct ScriptedTransport {
        script: Arc<Mutex<VecDeque<Result<HttpResponse, TransportError>>>>,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
    }

    #[derive(Clone)]
    struct RecordedRequest {
        url: String,
        body: Vec<u8>,
    }

    impl ScriptedTransport {
        fn enqueue(&self, response: Result<HttpResponse, TransportError>) {
            self.script.lock().unwrap().push_back(response);
        }
        fn request_count(&self) -> usize {
            self.requests.lock().unwrap().len()
        }
        fn last_body(&self) -> serde_json::Value {
            self.requests
                .lock()
                .unwrap()
                .last()
                .map(|r| serde_json::from_slice(&r.body).unwrap_or_default())
                .unwrap_or_default()
        }
        fn last_url(&self) -> String {
            self.requests
                .lock()
                .unwrap()
                .last()
                .map(|r| r.url.clone())
                .unwrap_or_default()
        }
    }

    impl HttpTransport for ScriptedTransport {
        fn post_json(
            &self,
            url: &str,
            _headers: &[(&str, String)],
            body: &[u8],
            _timeout: Duration,
        ) -> Result<HttpResponse, TransportError> {
            self.requests.lock().unwrap().push(RecordedRequest {
                url: url.to_string(),
                body: body.to_vec(),
            });
            self.script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(TransportError::connect()))
        }
    }

    fn login_response() -> HttpResponse {
        HttpResponse {
            status: 200,
            content_type: "application/json".to_string(),
            body: serde_json::json!({"userId":"u-1","token":"tok-secret","maxAge":3600})
                .to_string()
                .into_bytes(),
        }
    }

    fn sse_translation(text: &str) -> HttpResponse {
        let event = format!(
            "data: {}\n\n",
            serde_json::json!({"choices":[{"delta":{"content":text}}]})
        );
        HttpResponse {
            status: 200,
            content_type: "text/event-stream".to_string(),
            body: event.into_bytes(),
        }
    }

    fn json_response(status: u16, body: &str) -> HttpResponse {
        HttpResponse {
            status,
            content_type: "application/json".to_string(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn client(
        mode: TranslationMode,
        transport: ScriptedTransport,
    ) -> DirectTranslationClient<ScriptedTransport> {
        DirectTranslationClient::with_transport(mode, transport, DirectClientConfig::default())
    }

    fn req(text: &str, target: &str) -> DirectTranslateRequest {
        DirectTranslateRequest {
            text: text.to_string(),
            source: Some("en".to_string()),
            target: target.to_string(),
        }
    }

    // ---- 模式开关 ----------------------------------------------------------

    #[test]
    fn mode_parse_accepts_aliases_and_defaults_local_direct() {
        assert_eq!(
            TranslationMode::parse("local_direct"),
            Some(TranslationMode::LocalDirect)
        );
        assert_eq!(
            TranslationMode::parse("LOCAL"),
            Some(TranslationMode::LocalDirect)
        );
        assert_eq!(
            TranslationMode::parse("direct"),
            Some(TranslationMode::LocalDirect)
        );
        assert_eq!(
            TranslationMode::parse("server_proxy"),
            Some(TranslationMode::ServerProxy)
        );
        assert_eq!(
            TranslationMode::parse("proxy"),
            Some(TranslationMode::ServerProxy)
        );
        assert_eq!(TranslationMode::parse("off"), Some(TranslationMode::Off));
        assert_eq!(TranslationMode::parse("0"), Some(TranslationMode::Off));
        assert_eq!(TranslationMode::parse("weird"), None);
        assert_eq!(TranslationMode::default(), TranslationMode::LocalDirect);
        assert_eq!(TranslationMode::LocalDirect.as_str(), "local_direct");
        assert!(TranslationMode::LocalDirect.is_enabled());
        assert!(!TranslationMode::Off.is_enabled());
    }

    #[test]
    fn off_mode_returns_disabled_without_any_request() {
        let transport = ScriptedTransport::default();
        let probe = transport.clone();
        let c = client(TranslationMode::Off, transport);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::Disabled);
        assert_eq!(probe.request_count(), 0);
    }

    // ---- consent ----------------------------------------------------------

    #[test]
    fn consent_grant_expire_and_revoke() {
        let consent = LocalConsent::new(Arc::new(MemoryConsentStore::default()), 1000);
        assert!(!consent.status_at(0).granted);
        let expires = consent.grant_at(1000, None).unwrap();
        assert_eq!(expires, 2000);
        assert!(consent.status_at(1500).granted);
        assert!(!consent.status_at(2001).granted);
        consent.revoke().unwrap();
        assert!(!consent.status_at(1500).granted);
    }

    #[test]
    fn no_consent_blocks_before_network() {
        let transport = ScriptedTransport::default();
        let probe = transport.clone();
        let c = client(TranslationMode::LocalDirect, transport);
        let err = c.translate(req("hello", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::ConsentRequired);
        assert_eq!(probe.request_count(), 0, "未授权不得发请求");
    }

    // ---- 本地限流 ---------------------------------------------------------

    #[test]
    fn local_rate_limiter_rejects_burst_and_resets_after_window() {
        let limiter = LocalRateLimiter::new(2, 1000);
        assert!(limiter.check_at(0).is_ok());
        assert!(limiter.check_at(100).is_ok());
        let err = limiter.check_at(200).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::RateLimited);
        // 窗口滑过：最早的命中过期，允许新请求。
        assert!(limiter.check_at(1101).is_ok());
        assert_eq!(limiter.remaining_at(1101), 1);
        limiter.reset();
        assert_eq!(limiter.remaining_at(1101), 2);
    }

    #[test]
    fn local_rate_limit_triggers_before_network() {
        let transport = ScriptedTransport::default();
        let config = DirectClientConfig {
            rate_per_minute: 1,
            ..DirectClientConfig::default()
        };
        let c = DirectTranslationClient::with_transport(
            TranslationMode::LocalDirect,
            transport,
            config,
        );
        c.grant_consent(0, Some(10_000)).unwrap();
        // 第一次会进入网络（fake 无脚本 → connect 错误），但限流计数已占用；
        // 第二次在发请求前被本地限流拦截。
        let _ = c.translate(req("a", "zh"), 100);
        let err = c.translate(req("b", "zh"), 200).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::RateLimited);
    }

    // ---- local_direct 成功与错误映射 --------------------------------------

    fn granted_client(transport: ScriptedTransport) -> DirectTranslationClient<ScriptedTransport> {
        let c = client(TranslationMode::LocalDirect, transport);
        c.grant_consent(0, Some(10_000_000)).unwrap();
        c
    }

    #[test]
    fn local_direct_success_uses_same_hunyuan_kernel() {
        let transport = ScriptedTransport::default();
        let probe = transport.clone();
        transport.enqueue(Ok(login_response()));
        transport.enqueue(Ok(sse_translation("你好，世界")));
        let c = granted_client(transport);
        let out = c.translate(req("Hello, world", "zh-CN"), 1_000).unwrap();
        assert_eq!(out.text, "你好，世界");
        assert_eq!(out.provider, "hunyuan");
        assert_eq!(out.mode, TranslationMode::LocalDirect);
        assert_eq!(out.target_language, "zh-CN");
        // 上游 body 用归一化语言码；结果 DTO 不含 token。
        let body = probe.last_body();
        assert_eq!(body["target_language"], "zh");
        assert!(probe.last_url().ends_with("/api/v1/translate"));
        assert!(out
            .text
            .chars()
            .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)));
        assert!(serde_json::to_value(&out).unwrap().get("token").is_none());
    }

    #[test]
    fn local_direct_upstream_429_maps_to_upstream_rate_limited() {
        let transport = ScriptedTransport::default();
        transport.enqueue(Ok(login_response()));
        transport.enqueue(Ok(json_response(429, r#"{"error":{"code":"rate_limit"}}"#)));
        let c = granted_client(transport);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::UpstreamRateLimited);
        assert!(err.user_message().contains("繁忙"));
    }

    #[test]
    fn local_direct_upstream_503_maps_to_unavailable() {
        let transport = ScriptedTransport::default();
        transport.enqueue(Ok(login_response()));
        transport.enqueue(Ok(json_response(503, "{}")));
        let c = granted_client(transport);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::UpstreamUnavailable);
    }

    #[test]
    fn local_direct_connect_failure_is_no_network_not_fake_success() {
        let transport = ScriptedTransport::default();
        transport.enqueue(Err(TransportError::connect()));
        let c = granted_client(transport);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::NoNetwork);
        assert!(err.user_message().contains("网络"));
    }

    #[test]
    fn local_direct_timeout_maps_to_timeout() {
        let transport = ScriptedTransport::default();
        transport.enqueue(Ok(login_response()));
        transport.enqueue(Err(TransportError::timeout()));
        let c = granted_client(transport);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::Timeout);
    }

    #[test]
    fn local_direct_auth_failure_after_relogin_maps_unauthorized() {
        let transport = ScriptedTransport::default();
        transport.enqueue(Ok(login_response()));
        transport.enqueue(Ok(json_response(401, "{}")));
        transport.enqueue(Ok(login_response()));
        transport.enqueue(Ok(json_response(403, "{}")));
        let c = granted_client(transport);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::Unauthorized);
    }

    #[test]
    fn cancel_before_call_returns_cancelled_and_no_request() {
        let transport = ScriptedTransport::default();
        let probe = transport.clone();
        let c = granted_client(transport);
        c.cancel();
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::Cancelled);
        assert_eq!(probe.request_count(), 0);
    }

    #[test]
    fn invalid_arguments_rejected_before_network() {
        let transport = ScriptedTransport::default();
        let probe = transport.clone();
        let c = granted_client(transport);
        assert_eq!(
            c.translate(req("   ", "zh"), 1_000)
                .unwrap_err()
                .code_enum(),
            DirectErrorCode::InvalidArgument
        );
        let mut long = req("a", "zh");
        long.text = "a".repeat(MAX_CHARS + 1);
        assert_eq!(
            c.translate(long, 1_000).unwrap_err().code_enum(),
            DirectErrorCode::InvalidArgument
        );
        assert_eq!(probe.request_count(), 0);
    }

    // ---- server_proxy 回退 -------------------------------------------------

    fn proxy_client(
        mode: TranslationMode,
        provider_transport: ScriptedTransport,
        proxy_transport: ScriptedTransport,
    ) -> DirectTranslationClient<ScriptedTransport> {
        let c = DirectTranslationClient::with_transport(
            mode,
            provider_transport,
            DirectClientConfig::default(),
        );
        c.set_server_proxy(ServerProxyClient::new("http://proxy.test", proxy_transport));
        c.grant_consent(0, Some(10_000_000)).unwrap();
        c
    }

    #[test]
    fn server_proxy_without_url_is_honest_config_error() {
        let transport = ScriptedTransport::default();
        let c = granted_client(transport); // local_direct
        c.set_mode(TranslationMode::ServerProxy);
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::ServerProxyUnconfigured);
    }

    #[test]
    fn server_proxy_success_returns_server_mode_result() {
        let proxy = ScriptedTransport::default();
        proxy.enqueue(Ok(json_response(
            200,
            r#"{"text":"你好","source_language":"en","target_language":"zh","confidence":1.0,"provider":"hunyuan"}"#,
        )));
        let c = proxy_client(
            TranslationMode::ServerProxy,
            ScriptedTransport::default(),
            proxy,
        );
        let out = c.translate(req("hello", "zh"), 1_000).unwrap();
        assert_eq!(out.text, "你好");
        assert_eq!(out.mode, TranslationMode::ServerProxy);
        assert_eq!(out.provider, "hunyuan");
    }

    #[test]
    fn server_proxy_429_maps_rate_limited() {
        let proxy = ScriptedTransport::default();
        proxy.enqueue(Ok(json_response(429, r#"{"error":"RATE_LIMITED"}"#)));
        let c = proxy_client(
            TranslationMode::ServerProxy,
            ScriptedTransport::default(),
            proxy,
        );
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::RateLimited);
    }

    #[test]
    fn server_proxy_503_maps_unavailable() {
        let proxy = ScriptedTransport::default();
        proxy.enqueue(Ok(json_response(
            503,
            r#"{"error":"DEPENDENCY_UNAVAILABLE"}"#,
        )));
        let c = proxy_client(
            TranslationMode::ServerProxy,
            ScriptedTransport::default(),
            proxy,
        );
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::UpstreamUnavailable);
    }

    #[test]
    fn server_proxy_no_network_maps_no_network() {
        let proxy = ScriptedTransport::default();
        proxy.enqueue(Err(TransportError::connect()));
        let c = proxy_client(
            TranslationMode::ServerProxy,
            ScriptedTransport::default(),
            proxy,
        );
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::NoNetwork);
    }

    #[test]
    fn server_proxy_empty_success_body_is_rejected_not_faked() {
        let proxy = ScriptedTransport::default();
        proxy.enqueue(Ok(json_response(200, r#"{"text":""}"#)));
        let c = proxy_client(
            TranslationMode::ServerProxy,
            ScriptedTransport::default(),
            proxy,
        );
        let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
        assert_eq!(err.code_enum(), DirectErrorCode::BadResponse);
    }

    #[test]
    fn server_url_validation_accepts_http_https_only() {
        assert!(validate_server_url("https://api.example.com").is_ok());
        assert!(validate_server_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_server_url("ftp://x").is_err());
        assert!(validate_server_url("").is_err());
    }
}
