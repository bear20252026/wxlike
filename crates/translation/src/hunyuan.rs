//! 腾讯混元（Hy）文本翻译供应商 —— 软件内真实可用的翻译内核。
//!
//! 权威接口规格来自用户提供的独立脚本（匿名登录 → SSE/JSON 翻译）：
//!
//! 1. `POST {base}/api/login/anon`，body `{deviceId}`（uuid v4，进程内生成、
//!    只存内存、不落盘），返回 `{userId, token, maxAge}`。
//! 2. `POST {base}/api/v1/translate`，头 `X-Source: pc_plugin`、
//!    `X-ID: <userId>`、`X-Token: <token>`，body
//!    `{source_text, source_language, target_language, scene}`；
//!    返回 SSE（chat-completions 形状）或整段 JSON。
//!
//! 设计约束（与任务红线一致）：
//! * 供应商层**绝不**返回样例译文或“看起来成功”的空串；上游任何失败都映射成
//!   [`ProviderError`]，由编排层统一对外报 `DEPENDENCY_UNAVAILABLE`（503）。
//! * 原文、译文、token、userId 不写日志、不写磁盘；本模块的错误信息全部是
//!   静态分类文案，不回显正文或凭据。
//! * 测试不依赖外网：[`HttpTransport`] 可注入 fake，生产实现 [`UreqTransport`]
//!   只在真实装配时使用。
//!
//! 阶段二（FFI/UI）对接形状见 `artifacts/agent-reports/translate-report.md`。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use crate::ports::{ProviderError, Translation, TranslationProvider};

/// 混元翻译默认基址（脚本实测可用）。
pub const DEFAULT_BASE_URL: &str = "https://translate.hunyuan.tencent.com";
const ANON_LOGIN_PATH: &str = "/api/login/anon";
const TRANSLATE_PATH: &str = "/api/v1/translate";
const X_SOURCE: &str = "pc_plugin";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// 凭据提前续期窗口：脚本为提前 60s。
const TOKEN_REFRESH_LEAD_MS: i64 = 60_000;
/// 上游未返回 maxAge 时的保守内存缓存 TTL（避免每次翻译都匿名登录）。
const DEFAULT_AUTH_TTL_MS: i64 = 3_600_000;
/// 单段字符上限（Unicode 字符计数，不是字节），与扩展/脚本一致。
pub const MAX_CHARS: usize = 10_000;
/// 上游场景码：auto 通用（本供应商不暴露 scene/style，固定走通用场景）。
const SCENE_AUTO: &str = "web_auto";
/// 结果里的供应商标识（对外响应 `provider` 字段）。
pub const PROVIDER_ID: &str = "hunyuan";
/// 上游请求超时：脚本 urlopen timeout=60s。
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// 接口接受的语言代码（权威表，逐字来自脚本 `SUPPORTED_LANGS`）。
pub const SUPPORTED_LANGS: &[&str] = &[
    "zh", "zh-TR", "yue", "en", "ja", "ko", "fr", "de", "es", "pt", "ru", "ar", "it", "th", "tr",
    "vi", "ms", "id", "fil", "hi", "pl", "cs", "nl", "km", "my", "fa", "gu", "ur", "te", "mr",
    "he", "bn", "ta", "uk", "bo", "kk", "mn", "ug",
];

/// 常见写法 → 接口代码（权威表，逐字来自脚本 `LANG_ALIASES`）。
pub const LANG_ALIASES: &[(&str, &str)] = &[
    ("zh-cn", "zh"),
    ("zh-hans", "zh"),
    ("zh-tw", "zh-TR"),
    ("zh-hant", "zh-TR"),
    ("zh-hk", "zh-TR"),
    ("pt-br", "pt"),
    ("in", "id"),
    ("tl", "fil"),
    ("no", "nl"),
];

/// 把 `en-US`、`zh-cn`、`zh-tw`、`pt-br`、`tl`、`in` 等写法归一成上游代码。
///
/// 与脚本不同：未知语言**不**原样交给上游判断，而是返回明确错误，避免静默
/// 回退成默认英文。`auto`/空串归一为 `"auto"`（源语言自动检测）。
pub fn normalize_language(input: &str) -> Result<String, HunyuanError> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok("auto".to_string());
    }
    let lower = trimmed.to_lowercase();
    if let Some((_, canonical)) = LANG_ALIASES.iter().find(|(alias, _)| *alias == lower) {
        return Ok((*canonical).to_string());
    }
    if SUPPORTED_LANGS.contains(&trimmed) {
        return Ok(trimmed.to_string());
    }
    if SUPPORTED_LANGS.contains(&lower.as_str()) {
        return Ok(lower);
    }
    let base = lower.split('-').next().unwrap_or(lower.as_str());
    if let Some((_, canonical)) = LANG_ALIASES.iter().find(|(alias, _)| *alias == base) {
        return Ok((*canonical).to_string());
    }
    if SUPPORTED_LANGS.contains(&base) {
        return Ok(base.to_string());
    }
    Err(HunyuanError::unknown_language())
}

// ---------------------------------------------------------------------------
// 传输层：可注入的 HTTP 抽象 + 生产 ureq 实现
// ---------------------------------------------------------------------------

/// 传输层错误类别（只到粒度，不携带上游正文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportErrorKind {
    /// 连接/DNS/IO 失败。
    Connect,
    /// 超时。
    Timeout,
}

/// 传输层错误。`message` 只放静态分类，避免把 URL/正文/凭据带进错误链。
#[derive(Debug, Clone)]
pub struct TransportError {
    pub kind: TransportErrorKind,
    pub message: String,
}

impl TransportError {
    pub fn new(kind: TransportErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    pub fn connect() -> Self {
        Self::new(
            TransportErrorKind::Connect,
            "hunyuan transport connect failed",
        )
    }
    pub fn timeout() -> Self {
        Self::new(TransportErrorKind::Timeout, "hunyuan transport timed out")
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for TransportError {}

/// 一次 HTTP 响应：状态码、content-type、完整响应体。
///
/// 生产传输把响应体读全后返回；测试 fake 可直接构造任意字节（含跨 chunk 的
/// SSE 分片，由 [`SseDecoder`] 负责拼接）。
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// 可注入的 HTTP 传输（**同步**）。生产用 [`UreqTransport`]，测试注入 fake。
///
/// 刻意做成同步：Android UniFFI 导出的是阻塞方法、App 进程内不一定有 tokio
/// runtime；Windows Tauri command 用 `tauri::async_runtime::spawn_blocking` 包一层；
/// 服务端 async 编排则在 [`TranslationProvider`] 的 async 实现里用
/// `tokio::task::spawn_blocking` 调用同一个同步内核。三端共用这一套翻译实现，
/// 不存在第二套 HTTP/解析逻辑。
pub trait HttpTransport: Send + Sync {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &[u8],
        timeout: Duration,
    ) -> Result<HttpResponse, TransportError>;
}

/// 基于 ureq 3 的生产传输：阻塞 IO 跑在 `spawn_blocking`，不阻塞 async 运行时。
#[derive(Debug, Clone, Default)]
pub struct UreqTransport;

impl HttpTransport for UreqTransport {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &[u8],
        timeout: Duration,
    ) -> Result<HttpResponse, TransportError> {
        // 同步阻塞 IO：调用方负责把它放到合适的线程（FFI 调用线程 / Tauri
        // blocking 线程池 / 服务端 spawn_blocking），不要在 UI 主线程直接调。
        let owned_headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect();
        post_blocking(url, &owned_headers, body, timeout)
    }
}

fn post_blocking(
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    timeout: Duration,
) -> Result<HttpResponse, TransportError> {
    let mut request = ureq::post(url)
        .config()
        .timeout_global(Some(timeout))
        // 4xx/5xx 不当传输错误：状态码交给供应商层做 401/403 重登与分类。
        .http_status_as_error(false)
        // 绝不跟随重定向：请求带 X-Token，3xx 跟随等于把凭据外泄到 Location。
        .max_redirects(0)
        .build();
    for (name, value) in headers {
        request = request.header(name.as_str(), value);
    }
    let mut response = request.send(body).map_err(|error| match error {
        ureq::Error::Timeout(_) => TransportError::timeout(),
        _ => TransportError::connect(),
    })?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let response_body = response
        .body_mut()
        .read_to_vec()
        .map_err(|_| TransportError::connect())?;
    Ok(HttpResponse {
        status,
        content_type,
        body: response_body,
    })
}

// ---------------------------------------------------------------------------
// SSE 增量解析（纯函数，跨 chunk 安全）
// ---------------------------------------------------------------------------

/// SSE 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseOutcome {
    pub text: String,
    pub detected_language: Option<String>,
    pub error: Option<String>,
    pub blocked: bool,
    pub done: bool,
}

/// 有状态 SSE 解码器：保留跨 chunk 的半行，只抽取
/// `choices[0].delta.content` 增量，`[DONE]`/`finish_reason=stop` 终止。
#[derive(Debug, Default)]
pub struct SseDecoder {
    pending: Vec<u8>,
    text: String,
    detected_language: Option<String>,
    error: Option<String>,
    blocked: bool,
    done: bool,
    saw_data: bool,
}

impl SseDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂入任意长度的响应字节块；可多次调用，半行留在内部缓冲等下一块。
    pub fn feed(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        let mut line_start = 0;
        let mut index = 0;
        while index < self.pending.len() {
            if self.pending[index] == b'\n' {
                // 先把完整行拷出，避免与 process_line 的 &mut self 借用冲突。
                let line = self.pending[line_start..index].to_vec();
                self.process_line(&line);
                line_start = index + 1;
            }
            index += 1;
        }
        self.pending.drain(..line_start);
    }

    /// 流结束：处理最后一个没有换行符的行并产出结果。
    pub fn finish(mut self) -> SseOutcome {
        if !self.pending.is_empty() {
            let rest = std::mem::take(&mut self.pending);
            self.process_line(&rest);
        }
        SseOutcome {
            text: self.text,
            detected_language: self.detected_language,
            error: self.error,
            blocked: self.blocked,
            done: self.done,
        }
    }

    /// 是否见过至少一个 `data:` 行（用于区分 SSE 与整段 JSON 回退）。
    pub fn saw_data(&self) -> bool {
        self.saw_data
    }

    fn process_line(&mut self, raw: &[u8]) {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches('\r').trim();
        if line.is_empty() || !line.starts_with("data:") {
            return;
        }
        self.saw_data = true;
        let data = line[5..].trim_start();
        if data == "[DONE]" {
            self.done = true;
            return;
        }
        let payload: serde_json::Value = match serde_json::from_str(data) {
            Ok(value) => value,
            Err(_) => return, // 与脚本一致：坏 data 行跳过，不中断流
        };
        if payload.get("error").is_some() {
            if self.error.is_none() {
                // 只保留静态分类，不把上游 error.message 透传（可能含正文片段）。
                self.error = Some("upstream reported an error".to_string());
            }
            return;
        }
        if let Some(detected) = payload.get("detected_language") {
            let code = detected.as_str().map(str::to_owned).or_else(|| {
                detected
                    .get("code")
                    .and_then(|c| c.as_str())
                    .map(str::to_owned)
            });
            if let Some(code) = code {
                if self.detected_language.is_none() {
                    self.detected_language = Some(code);
                }
            }
        }
        let choice = payload
            .get("choices")
            .and_then(|choices| choices.as_array())
            .and_then(|choices| choices.first());
        if let Some(choice) = choice {
            if let Some(content) = choice
                .get("delta")
                .and_then(|delta| delta.get("content"))
                .and_then(|content| content.as_str())
            {
                self.text.push_str(content);
            }
            match choice
                .get("finish_reason")
                .and_then(|reason| reason.as_str())
            {
                Some("stop") => self.done = true,
                Some("error") if self.error.is_none() => {
                    self.error = Some("upstream finish_reason=error".to_string());
                }
                Some("content_filter") => self.blocked = true,
                _ => {}
            }
        }
    }
}

/// 非 SSE 的整段 JSON 回退：`translated_text` / `translation`。
fn parse_json_body(body: &[u8]) -> Result<SseOutcome, HunyuanError> {
    let payload: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| HunyuanError::bad_response())?;
    if payload.get("error").is_some() {
        return Err(HunyuanError::upstream_error());
    }
    let text = payload
        .get("translated_text")
        .or_else(|| payload.get("translation"))
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let detected_language = payload.get("detected_language").and_then(|detected| {
        detected.as_str().map(str::to_owned).or_else(|| {
            detected
                .get("code")
                .and_then(|c| c.as_str())
                .map(str::to_owned)
        })
    });
    Ok(SseOutcome {
        text,
        detected_language,
        ..SseOutcome::default()
    })
}

// ---------------------------------------------------------------------------
// 供应商错误（内部细粒度分类 → 对外 ProviderError）
// ---------------------------------------------------------------------------

/// 混元供应商内部失败类别。对外只映射成 [`ProviderError`] 四变体，
/// 但测试可经 [`HunyuanError::kind`] 断言细分原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunyuanFailure {
    /// 网络/连接失败。
    Transport,
    /// 超时。
    Timeout,
    /// 401/403 重登一次后仍被拒。
    Auth,
    /// 429 限流（不高频重试）。
    RateLimited,
    /// 上游 5xx。
    UpstreamBadGateway,
    /// 响应无法解析或为空。
    BadResponse,
    /// 未知语言代码。
    UnknownLanguage,
    /// 超过 10000 字符。
    TooLong,
    /// 上游返回空译文（绝不兜底成样例）。
    EmptyResult,
    /// 入参为空。
    EmptyInput,
    /// 内容被上游过滤。
    ContentBlocked,
    /// 内部状态（如锁中毒）。
    Internal,
}

/// 供应商错误。`message` 为静态分类文案（最多带上游 HTTP 状态码），
/// 不含原文/译文/token。
#[derive(Debug, Clone)]
pub struct HunyuanError {
    kind: HunyuanFailure,
    message: String,
}

impl HunyuanError {
    fn new(kind: HunyuanFailure, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    pub fn kind(&self) -> HunyuanFailure {
        self.kind
    }
    pub fn message(&self) -> &str {
        &self.message
    }

    fn transport() -> Self {
        Self::new(HunyuanFailure::Transport, "hunyuan transport unavailable")
    }
    fn timeout() -> Self {
        Self::new(HunyuanFailure::Timeout, "hunyuan request timed out")
    }
    fn auth_failed() -> Self {
        Self::new(
            HunyuanFailure::Auth,
            "hunyuan authentication rejected after one re-login",
        )
    }
    fn rate_limited() -> Self {
        Self::new(HunyuanFailure::RateLimited, "hunyuan rate limited")
    }
    fn upstream_bad_gateway(status: u16) -> Self {
        // 状态码是上游 HTTP 分类，不含正文；保留数字便于排障。
        Self::new(
            HunyuanFailure::UpstreamBadGateway,
            format!("hunyuan upstream status {status}"),
        )
    }
    fn bad_status(status: u16) -> Self {
        Self::new(
            HunyuanFailure::BadResponse,
            format!("hunyuan unexpected status {status}"),
        )
    }
    fn bad_response() -> Self {
        Self::new(HunyuanFailure::BadResponse, "hunyuan response unparseable")
    }
    fn upstream_error() -> Self {
        Self::new(
            HunyuanFailure::BadResponse,
            "hunyuan upstream reported error",
        )
    }
    fn unknown_language() -> Self {
        Self::new(
            HunyuanFailure::UnknownLanguage,
            "unsupported translation language",
        )
    }
    fn too_long(_chars: usize) -> Self {
        Self::new(HunyuanFailure::TooLong, "text exceeds 10000 characters")
    }
    fn empty_result() -> Self {
        Self::new(
            HunyuanFailure::EmptyResult,
            "hunyuan returned an empty translation",
        )
    }
    fn empty_input() -> Self {
        Self::new(HunyuanFailure::EmptyInput, "empty translation input")
    }
    fn content_blocked() -> Self {
        Self::new(
            HunyuanFailure::ContentBlocked,
            "hunyuan content filter blocked translation",
        )
    }
    fn internal() -> Self {
        Self::new(
            HunyuanFailure::Internal,
            "hunyuan provider internal state error",
        )
    }
}

impl std::fmt::Display for HunyuanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HunyuanError {}

impl From<HunyuanError> for ProviderError {
    fn from(error: HunyuanError) -> Self {
        match error.kind() {
            HunyuanFailure::Timeout => ProviderError::Timeout,
            HunyuanFailure::UpstreamBadGateway | HunyuanFailure::BadResponse => {
                ProviderError::BadGateway
            }
            // 鉴权/限流/超限/未知语言/空结果/过滤/传输/内部：编排层统一映射为
            // DEPENDENCY_UNAVAILABLE（503），不向客户端泄露细分原因。
            _ => ProviderError::Unavailable,
        }
    }
}

// ---------------------------------------------------------------------------
// 供应商主体
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct AuthCache {
    user_id: String,
    token: String,
    expires_at_ms: i64,
}

/// 腾讯混元翻译供应商。
///
/// 泛型 `T` 为传输层：生产用 [`UreqTransport`]，测试注入 fake。构造时可注入
/// `base_url`、传输层、时钟与超时；deviceId 在进程内随机生成一次，仅存内存。
///
/// 克隆句柄共享同一份内存凭据缓存与登录锁（`Arc<Mutex<_>>`），因此 async 包装
/// 把 `self` 克隆进 `spawn_blocking` 闭包时，并发登录去重与 token 缓存不会丢。
#[derive(Clone)]
pub struct HunyuanProvider<T: HttpTransport = UreqTransport> {
    base_url: String,
    device_id: String,
    transport: T,
    auth: Arc<Mutex<Option<AuthCache>>>,
    /// 并发匿名登录去重：同一时刻只允许一个登录请求，其余等锁后读缓存。
    login_lock: Arc<Mutex<()>>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    timeout: Duration,
    max_chars: usize,
}

impl HunyuanProvider<UreqTransport> {
    /// 生产默认构造：官方基址 + ureq 传输 + 60s 超时。
    pub fn new() -> Self {
        Self::with_transport(UreqTransport)
    }

    /// 指定基址（测试/私有部署），其余用生产默认。
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let mut provider = Self::new();
        provider.base_url = normalize_base_url(base_url.into());
        provider
    }
}

impl Default for HunyuanProvider<UreqTransport> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: HttpTransport> HunyuanProvider<T> {
    /// 注入传输层构造（base_url 用官方默认）。
    pub fn with_transport(transport: T) -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            device_id: new_device_id(),
            transport,
            auth: Arc::new(Mutex::new(None)),
            login_lock: Arc::new(Mutex::new(())),
            now_ms: Arc::new(default_now_ms),
            timeout: DEFAULT_TIMEOUT,
            max_chars: MAX_CHARS,
        }
    }

    /// 同时注入基址与传输层（离线测试主入口）。
    pub fn with_base_url_and_transport(base_url: impl Into<String>, transport: T) -> Self {
        let mut provider = Self::with_transport(transport);
        provider.base_url = normalize_base_url(base_url.into());
        provider
    }

    /// 注入时钟（token 过期测试用）。
    pub fn with_now_fn(mut self, now_ms: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        self.now_ms = now_ms;
        self
    }

    /// 覆盖上游超时。
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 覆盖单段字符上限（测试边界用）。
    pub fn with_max_chars(mut self, max_chars: usize) -> Self {
        self.max_chars = max_chars;
        self
    }

    /// 进程内稳定的设备 ID（不落盘）。
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    fn login_url(&self) -> String {
        format!("{}{}", self.base_url, ANON_LOGIN_PATH)
    }

    fn translate_url(&self) -> String {
        format!("{}{}", self.base_url, TRANSLATE_PATH)
    }

    fn cached_auth(&self) -> Option<AuthCache> {
        self.auth.lock().ok().and_then(|guard| guard.clone())
    }

    /// 取有效凭据；`force=true` 时跳过缓存直接重登。并发调用经 login_lock 去重。
    fn ensure_auth(&self, force: bool) -> Result<AuthCache, HunyuanError> {
        if !force {
            if let Some(auth) = self.cached_auth() {
                if auth.expires_at_ms > (self.now_ms)() + TOKEN_REFRESH_LEAD_MS {
                    return Ok(auth);
                }
            }
        }
        let _guard = self
            .login_lock
            .lock()
            .map_err(|_| HunyuanError::internal())?;
        // 拿到锁后双重检查：可能前一个调用已经完成登录。
        if !force {
            if let Some(auth) = self.cached_auth() {
                if auth.expires_at_ms > (self.now_ms)() + TOKEN_REFRESH_LEAD_MS {
                    return Ok(auth);
                }
            }
        }
        self.login()
    }

    fn login(&self) -> Result<AuthCache, HunyuanError> {
        let body = serde_json::json!({"deviceId": self.device_id}).to_string();
        let headers = vec![
            ("accept", "application/json".to_string()),
            ("content-type", "application/json".to_string()),
            ("user-agent", USER_AGENT.to_string()),
            ("x-source", X_SOURCE.to_string()),
        ];
        let response = self
            .transport
            .post_json(&self.login_url(), &headers, body.as_bytes(), self.timeout)
            .map_err(|error| match error.kind {
                TransportErrorKind::Timeout => HunyuanError::timeout(),
                TransportErrorKind::Connect => HunyuanError::transport(),
            })?;
        if !(200..300).contains(&response.status) {
            return Err(HunyuanError::auth_failed());
        }
        let value: serde_json::Value =
            serde_json::from_slice(&response.body).map_err(|_| HunyuanError::bad_response())?;
        let user_id = value
            .get("userId")
            .or_else(|| value.get("user_id"))
            .and_then(|v| v.as_str())
            .ok_or_else(HunyuanError::bad_response)?;
        let token = value
            .get("token")
            .and_then(|v| v.as_str())
            .ok_or_else(HunyuanError::bad_response)?;
        let max_age = value
            .get("maxAge")
            .or_else(|| value.get("max_age"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let now = (self.now_ms)();
        let expires_at_ms = if max_age > 0 {
            now + max_age * 1000
        } else {
            now + DEFAULT_AUTH_TTL_MS
        };
        let auth = AuthCache {
            user_id: user_id.to_string(),
            token: token.to_string(),
            expires_at_ms,
        };
        *self.auth.lock().map_err(|_| HunyuanError::internal())? = Some(auth.clone());
        Ok(auth)
    }

    fn post_translate(&self, auth: &AuthCache, body: &str) -> Result<HttpResponse, HunyuanError> {
        let headers = vec![
            ("accept", "text/event-stream".to_string()),
            ("cache-control", "no-cache".to_string()),
            ("content-type", "application/json".to_string()),
            ("user-agent", USER_AGENT.to_string()),
            ("x-source", X_SOURCE.to_string()),
            ("x-id", auth.user_id.clone()),
            ("x-token", auth.token.clone()),
        ];
        self.transport
            .post_json(
                &self.translate_url(),
                &headers,
                body.as_bytes(),
                self.timeout,
            )
            .map_err(|error| match error.kind {
                TransportErrorKind::Timeout => HunyuanError::timeout(),
                TransportErrorKind::Connect => HunyuanError::transport(),
            })
    }

    /// 同步翻译内核（唯一实现）。FFI/Tauri 直接调它；服务端 async trait 经
    /// `spawn_blocking` 调它。调用方不得在 UI 主线程直接阻塞调用。
    pub fn translate_blocking(
        &self,
        text: &str,
        source: Option<&str>,
        target: &str,
    ) -> Result<Translation, HunyuanError> {
        // 字符计数（Unicode scalar values），不是字节数。
        let char_count = text.chars().count();
        if char_count == 0 {
            return Err(HunyuanError::empty_input());
        }
        if char_count > self.max_chars {
            return Err(HunyuanError::too_long(char_count));
        }
        let target_norm = normalize_language(target)?;
        let source_norm = match source {
            Some(source) => normalize_language(source)?,
            None => "auto".to_string(),
        };
        let body = serde_json::json!({
            "source_text": text,
            "source_language": source_norm,
            "target_language": target_norm,
            "scene": SCENE_AUTO,
        })
        .to_string();

        let mut auth = self.ensure_auth(false)?;
        let mut relogged = false;
        loop {
            let response = self.post_translate(&auth, &body)?;
            match response.status {
                // 401/403：令牌被拒，强制重登**一次**后重试；第二次仍失败直接报错，
                // 绝不无限循环，也不高频重试。
                401 | 403 if !relogged => {
                    relogged = true;
                    auth = self.ensure_auth(true)?;
                    continue;
                }
                401 | 403 => return Err(HunyuanError::auth_failed()),
                429 => return Err(HunyuanError::rate_limited()),
                500..=599 => return Err(HunyuanError::upstream_bad_gateway(response.status)),
                200..=299 => return self.parse_response(&response, &source_norm, target),
                other => return Err(HunyuanError::bad_status(other)),
            }
        }
    }

    fn parse_response(
        &self,
        response: &HttpResponse,
        source_norm: &str,
        target_echo: &str,
    ) -> Result<Translation, HunyuanError> {
        let outcome = if response.content_type.contains("application/json") {
            parse_json_body(&response.body)?
        } else {
            let mut decoder = SseDecoder::new();
            decoder.feed(&response.body);
            if decoder.saw_data() {
                decoder.finish()
            } else {
                // 非 SSE 且没有 data 行：尝试整段 JSON 回退，失败再走 SSE 结果。
                parse_json_body(&response.body).unwrap_or_else(|_| decoder.finish())
            }
        };

        if outcome.blocked {
            return Err(HunyuanError::content_blocked());
        }
        if outcome.error.is_some() && outcome.text.is_empty() {
            return Err(HunyuanError::upstream_error());
        }
        if outcome.text.trim().is_empty() {
            // 上游返回空响应：绝不兜底成样例译文。
            return Err(HunyuanError::empty_result());
        }
        let source_language = outcome
            .detected_language
            .unwrap_or_else(|| source_norm.to_string());
        Ok(Translation {
            text: outcome.text,
            source_language,
            // 回显调用方传入的 target 标签，满足编排层
            // `target_language == 请求 target` 的校验；上游实际使用归一化代码。
            target_language: target_echo.to_string(),
            confidence: 1.0,
            provider: PROVIDER_ID.to_string(),
        })
    }
}

#[async_trait]
impl<T: HttpTransport + Clone + Send + Sync + 'static> TranslationProvider for HunyuanProvider<T> {
    async fn translate(
        &self,
        text: &str,
        source: Option<&str>,
        target: &str,
    ) -> Result<Translation, ProviderError> {
        // 服务端编排层：把阻塞 IO 丢到 blocking 线程池，不堵 tokio worker。
        // 克隆句柄共享 Arc 内的 token 缓存与登录锁，并发去重不丢。
        let provider = self.clone();
        let text = text.to_owned();
        let source = source.map(str::to_owned);
        let target = target.to_owned();
        let result = tokio::task::spawn_blocking(move || {
            provider.translate_blocking(&text, source.as_deref(), &target)
        })
        .await
        .map_err(|_| ProviderError::Unavailable)?;
        result.map_err(ProviderError::from)
    }
}

// ---------------------------------------------------------------------------
// 辅助函数
// ---------------------------------------------------------------------------

fn normalize_base_url(base: String) -> String {
    base.trim_end_matches('/').to_string()
}

fn default_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 生成 uuid v4 形式的设备 ID（rand 0.8，进程内稳定，不落盘）。
fn new_device_id() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // variant 10xx
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_be_bytes([bytes[4], bytes[5]]),
        u16::from_be_bytes([bytes[6], bytes[7]]),
        u16::from_be_bytes([bytes[8], bytes[9]]),
        u64::from_be_bytes([
            0, 0, bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
        ])
    )
}

// ---------------------------------------------------------------------------
// 离线测试：fake transport + 纯解析器单测
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeTransport {
        script: Mutex<VecDeque<Result<HttpResponse, TransportError>>>,
        requests: Mutex<Vec<RecordedRequest>>,
        login_delay: Duration,
    }

    #[derive(Clone)]
    struct RecordedRequest {
        url: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl FakeTransport {
        fn new() -> Self {
            Self::default()
        }
        fn enqueue(&self, response: Result<HttpResponse, TransportError>) {
            self.script.lock().unwrap().push_back(response);
        }
        fn requests(&self) -> Vec<RecordedRequest> {
            self.requests.lock().unwrap().clone()
        }
        fn login_count(&self) -> usize {
            self.requests()
                .iter()
                .filter(|r| r.url.ends_with(ANON_LOGIN_PATH))
                .count()
        }
        fn translate_count(&self) -> usize {
            self.requests()
                .iter()
                .filter(|r| r.url.ends_with(TRANSLATE_PATH))
                .count()
        }
        fn last_translate_body(&self) -> serde_json::Value {
            self.requests()
                .iter()
                .rev()
                .find(|r| r.url.ends_with(TRANSLATE_PATH))
                .map(|r| serde_json::from_slice(&r.body).unwrap())
                .unwrap_or_default()
        }
        fn last_translate_header(&self, name: &str) -> Option<String> {
            self.requests()
                .iter()
                .rev()
                .find(|r| r.url.ends_with(TRANSLATE_PATH))
                .and_then(|r| {
                    r.headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(name))
                        .map(|(_, v)| v.clone())
                })
        }
    }

    impl HttpTransport for FakeTransport {
        fn post_json(
            &self,
            url: &str,
            headers: &[(&str, String)],
            body: &[u8],
            _timeout: Duration,
        ) -> Result<HttpResponse, TransportError> {
            self.requests.lock().unwrap().push(RecordedRequest {
                url: url.to_string(),
                headers: headers
                    .iter()
                    .map(|(name, value)| (name.to_string(), value.clone()))
                    .collect(),
                body: body.to_vec(),
            });
            if self.login_delay > Duration::ZERO && url.ends_with(ANON_LOGIN_PATH) {
                std::thread::sleep(self.login_delay);
            }
            self.script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(TransportError::connect()))
        }
    }

    fn login_response(max_age: i64) -> HttpResponse {
        HttpResponse {
            status: 200,
            content_type: "application/json".to_string(),
            body: serde_json::json!({"userId":"u-1","token":"tok-1","maxAge":max_age})
                .to_string()
                .into_bytes(),
        }
    }

    fn sse_response(events: &[&str]) -> HttpResponse {
        let mut body = String::new();
        for event in events {
            body.push_str(event);
            if !event.ends_with("\n\n") {
                body.push_str("\n\n");
            }
        }
        HttpResponse {
            status: 200,
            content_type: "text/event-stream".to_string(),
            body: body.into_bytes(),
        }
    }

    fn delta_event(content: &str) -> String {
        format!(
            "data: {}\n",
            serde_json::json!({"choices":[{"delta":{"content":content}}]})
        )
    }

    fn done_event() -> String {
        "data: [DONE]\n".to_string()
    }

    fn json_response(status: u16, content_type: &str, body: &str) -> HttpResponse {
        HttpResponse {
            status,
            content_type: content_type.to_string(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn provider(transport: FakeTransport) -> HunyuanProvider<FakeTransport> {
        HunyuanProvider::with_base_url_and_transport("http://hunyuan.test", transport)
    }

    // ---- 语言归一 ---------------------------------------------------------

    #[test]
    fn language_aliases_normalize_to_upstream_codes() {
        let cases = [
            ("zh-cn", "zh"),
            ("zh-hans", "zh"),
            ("zh-tw", "zh-TR"),
            ("zh-hant", "zh-TR"),
            ("zh-hk", "zh-TR"),
            ("pt-br", "pt"),
            ("tl", "fil"),
            ("in", "id"),
            ("no", "nl"),
            ("en-US", "en"),
            ("ja", "ja"),
            ("AUTO", "auto"),
            ("", "auto"),
        ];
        for (input, expected) in cases {
            assert_eq!(
                normalize_language(input).unwrap(),
                expected,
                "input={input}"
            );
        }
    }

    #[test]
    fn unknown_language_is_rejected_not_defaulted() {
        // 注意：`zh-XX` 这类主语言已知的标签会按脚本 base 回退归一到 zh；
        // 真正未知的语言（无已知 base）必须明确报错，而不是默认英文。
        for bad in ["xx", "klingon", "e n", "zz-zz"] {
            let err = normalize_language(bad).unwrap_err();
            assert_eq!(err.kind(), HunyuanFailure::UnknownLanguage);
            // 错误文案静态，不回显输入。
            assert!(!err.message().contains(bad));
        }
    }

    // ---- SSE 解析 ---------------------------------------------------------

    #[test]
    fn sse_decoder_concatenates_deltas_and_handles_done() {
        let mut decoder = SseDecoder::new();
        decoder.feed(delta_event("你").as_bytes());
        decoder.feed(delta_event("好").as_bytes());
        decoder.feed(done_event().as_bytes());
        let outcome = decoder.finish();
        assert_eq!(outcome.text, "你好");
        assert!(outcome.done);
    }

    #[test]
    fn sse_decoder_handles_cross_chunk_splits_and_blank_lines() {
        let full = format!(
            "{}\n{}\n{}\n",
            delta_event("Hello"),
            delta_event(" world"),
            done_event()
        );
        // 逐字节喂入，强制跨 chunk 分片（含多字节 UTF-8 场景另测）。
        let mut decoder = SseDecoder::new();
        for byte in full.as_bytes() {
            decoder.feed(std::slice::from_ref(byte));
        }
        let outcome = decoder.finish();
        assert_eq!(outcome.text, "Hello world");
        assert!(outcome.done);
    }

    #[test]
    fn sse_decoder_handles_multibyte_char_split_across_chunks() {
        let event = delta_event("你好世界");
        let bytes = event.as_bytes();
        // 在每个多字节字符的中间切分（按 3 字节步进，必然切到 UTF-8 续字节）。
        let mut decoder = SseDecoder::new();
        for chunk in bytes.chunks(3) {
            decoder.feed(chunk);
        }
        let outcome = decoder.finish();
        assert_eq!(outcome.text, "你好世界");
    }

    #[test]
    fn sse_decoder_ignores_non_data_lines_and_empty_lines() {
        let raw = "event: message\n\n: keep-alive\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n";
        let mut decoder = SseDecoder::new();
        decoder.feed(raw.as_bytes());
        let outcome = decoder.finish();
        assert_eq!(outcome.text, "ok");
        assert!(outcome.done);
    }

    #[test]
    fn sse_decoder_captures_detected_language_and_finish_stop() {
        let raw = "data: {\"detected_language\":{\"code\":\"en\"},\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\n";
        let mut decoder = SseDecoder::new();
        decoder.feed(raw.as_bytes());
        let outcome = decoder.finish();
        assert_eq!(outcome.text, "hi");
        assert_eq!(outcome.detected_language.as_deref(), Some("en"));
        assert!(outcome.done);
    }

    #[test]
    fn json_body_fallback_parses_translated_text() {
        let body = r#"{"translated_text":"你好","detected_language":"en"}"#;
        let outcome = parse_json_body(body.as_bytes()).unwrap();
        assert_eq!(outcome.text, "你好");
        assert_eq!(outcome.detected_language.as_deref(), Some("en"));
    }

    // ---- 端到端（fake transport） ----------------------------------------

    #[test]
    fn translate_success_over_sse_with_normalized_body() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(sse_response(&[
            &delta_event("你好，世界"),
            &done_event(),
        ])));
        let provider = provider(transport);

        let result = provider
            .translate_blocking("Hello, world", Some("en-US"), "zh-CN")
            .unwrap();
        assert_eq!(result.text, "你好，世界");
        assert_eq!(result.provider, "hunyuan");
        // 回显调用方 target 标签（编排层相等校验），上游 body 用归一化代码。
        assert_eq!(result.target_language, "zh-CN");
        assert_eq!(result.source_language, "en");
        let body = provider_last_body(&provider);
        assert_eq!(body["target_language"], "zh");
        assert_eq!(body["source_language"], "en");
        assert_eq!(body["scene"], "web_auto");
        // 鉴权头齐全。
        assert_eq!(
            provider_last_header(&provider, "x-source").as_deref(),
            Some("pc_plugin")
        );
        assert_eq!(
            provider_last_header(&provider, "x-id").as_deref(),
            Some("u-1")
        );
        assert_eq!(
            provider_last_header(&provider, "x-token").as_deref(),
            Some("tok-1")
        );
    }

    fn provider_last_body(p: &HunyuanProvider<FakeTransport>) -> serde_json::Value {
        p.transport.last_translate_body()
    }
    fn provider_last_header(p: &HunyuanProvider<FakeTransport>, name: &str) -> Option<String> {
        p.transport.last_translate_header(name)
    }

    #[test]
    fn translate_success_over_json_fallback() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(json_response(
            200,
            "application/json",
            r#"{"translated_text":"你好","detected_language":"en"}"#,
        )));
        let provider = provider(transport);
        let result = provider.translate_blocking("hi", None, "zh").unwrap();
        assert_eq!(result.text, "你好");
        assert_eq!(result.source_language, "en");
    }

    #[test]
    fn token_cache_avoids_relogin_before_lead_window() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(sse_response(&[&delta_event("a"), &done_event()])));
        transport.enqueue(Ok(sse_response(&[&delta_event("b"), &done_event()])));
        let now = Arc::new(Mutex::new(0i64));
        let provider = provider(transport).with_now_fn({
            let now = Arc::clone(&now);
            Arc::new(move || *now.lock().unwrap())
        });

        provider.translate_blocking("a", None, "zh").unwrap();
        assert_eq!(provider.transport.login_count(), 1);
        assert_eq!(provider.transport.translate_count(), 1);

        // 30 分钟后：仍在提前 60s 续期窗口内（3600s - 60s = 3540s）。
        *now.lock().unwrap() = 30 * 60 * 1000;
        provider.translate_blocking("b", None, "zh").unwrap();
        assert_eq!(provider.transport.login_count(), 1, "有效期内不应重登");
        assert_eq!(provider.transport.translate_count(), 2);

        // 越过续期窗口：重新登录。
        *now.lock().unwrap() = 3541 * 1000;
        provider.transport.enqueue(Ok(login_response(3600)));
        provider
            .transport
            .enqueue(Ok(sse_response(&[&delta_event("c"), &done_event()])));
        provider.translate_blocking("c", None, "zh").unwrap();
        assert_eq!(provider.transport.login_count(), 2, "过期后应重登");
    }

    #[test]
    fn concurrent_calls_dedupe_anonymous_login() {
        let mut transport = FakeTransport::new();
        transport.login_delay = Duration::from_millis(80);
        transport.enqueue(Ok(login_response(3600)));
        for _ in 0..10 {
            transport.enqueue(Ok(sse_response(&[&delta_event("x"), &done_event()])));
        }
        let provider = Arc::new(provider(transport));
        let mut handles = Vec::new();
        for _ in 0..10 {
            let provider = Arc::clone(&provider);
            // 同步内核：用真实线程并发，验证 std 登录锁的去重语义（FFI/Tauri 同路径）。
            handles.push(std::thread::spawn(move || {
                provider.translate_blocking("hello", None, "zh")
            }));
        }
        for handle in handles {
            handle.join().unwrap().unwrap();
        }
        assert_eq!(provider.transport.login_count(), 1, "并发登录必须去重");
        assert_eq!(provider.transport.translate_count(), 10);
    }

    #[test]
    fn unauthorized_relogins_once_and_retries_once() {
        let transport = FakeTransport::new();
        // 初始登录
        transport.enqueue(Ok(login_response(3600)));
        // 第一次翻译 401
        transport.enqueue(Ok(json_response(
            401,
            "application/json",
            r#"{"error":{"message":"bad token"}}"#,
        )));
        // 强制重登
        transport.enqueue(Ok(login_response(3600)));
        // 重试成功
        transport.enqueue(Ok(sse_response(&[&delta_event("你好"), &done_event()])));
        let provider = provider(transport);

        let result = provider.translate_blocking("hi", None, "zh").unwrap();
        assert_eq!(result.text, "你好");
        assert_eq!(provider.transport.login_count(), 2);
        assert_eq!(provider.transport.translate_count(), 2);
    }

    #[test]
    fn second_unauthorized_after_relogin_fails_without_third_login() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(json_response(401, "application/json", "{}")));
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(json_response(403, "application/json", "{}")));
        let provider = provider(transport);

        let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::Auth);
        assert_eq!(provider.transport.login_count(), 2, "只允许重登一次");
        assert_eq!(provider.transport.translate_count(), 2, "只允许重试一次");
    }

    #[test]
    fn char_limit_enforced_on_unicode_count() {
        let transport = FakeTransport::new();
        let provider = provider(transport);

        // 10001 个 ASCII 字符 → 拒绝（不发请求）。
        let long_ascii = "a".repeat(10_001);
        let err = provider
            .translate_blocking(&long_ascii, None, "zh")
            .unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::TooLong);
        assert_eq!(provider.transport.translate_count(), 0);

        // 10001 个 CJK 字符（3 字节/字）→ 按字符数拒绝，不是字节数。
        let long_cjk = "你".repeat(10_001);
        let err = provider
            .translate_blocking(&long_cjk, None, "zh")
            .unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::TooLong);

        // 10000 个 CJK 字符通过校验（fake 返回固定 SSE）。
        provider.transport.enqueue(Ok(login_response(3600)));
        provider
            .transport
            .enqueue(Ok(sse_response(&[&delta_event("ok"), &done_event()])));
        let exactly = "你".repeat(10_000);
        let result = provider.translate_blocking(&exactly, None, "zh").unwrap();
        assert_eq!(result.text, "ok");
    }

    #[test]
    fn upstream_5xx_maps_to_bad_gateway() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(json_response(503, "application/json", "{}")));
        let provider = provider(transport);
        let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::UpstreamBadGateway);
        // 对外 trait 错误 → BadGateway（编排层映射 503）。
        let provider_error: ProviderError = err.into();
        assert_eq!(provider_error, ProviderError::BadGateway);
    }

    #[test]
    fn transport_timeout_maps_to_timeout() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Err(TransportError::timeout()));
        let provider = provider(transport);
        let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::Timeout);
        assert_eq!(ProviderError::from(err), ProviderError::Timeout);
    }

    #[test]
    fn bad_json_maps_to_bad_response_without_sample_text() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(json_response(
            200,
            "application/json",
            "not-json-at-all",
        )));
        let provider = provider(transport);
        let err = provider
            .translate_blocking("ZZSECRETZZ", None, "zh")
            .unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::BadResponse);
        // 错误文案不得包含原文。
        assert!(!err.message().contains("ZZSECRETZZ"));
    }

    #[test]
    fn empty_sse_result_is_rejected_not_faked() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(sse_response(&[&done_event()])));
        let provider = provider(transport);
        let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::EmptyResult);
        assert!(!err.message().contains("hi"));
    }

    #[test]
    fn sse_error_event_without_text_is_rejected() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(login_response(3600)));
        transport.enqueue(Ok(sse_response(&[
            "data: {\"error\":{\"message\":\"upstream failure\"}}\n",
            &done_event(),
        ])));
        let provider = provider(transport);
        let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::BadResponse);
    }

    #[test]
    fn unknown_target_language_fails_before_request() {
        let transport = FakeTransport::new();
        let provider = provider(transport);
        let err = provider
            .translate_blocking("hi", None, "klingon")
            .unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::UnknownLanguage);
        assert_eq!(provider.transport.translate_count(), 0);
    }

    #[test]
    fn empty_input_rejected() {
        let transport = FakeTransport::new();
        let provider = provider(transport);
        let err = provider.translate_blocking("", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::EmptyInput);
    }

    #[test]
    fn login_failure_is_auth_error() {
        let transport = FakeTransport::new();
        transport.enqueue(Ok(json_response(500, "application/json", "{}")));
        let provider = provider(transport);
        let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::Auth);
    }
}
