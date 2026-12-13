//! 传输层：可注入的同步 HTTP 抽象 + 生产 ureq 实现，以及请求级常量。

use std::time::Duration;

/// 匿名登录路径。
pub(super) const ANON_LOGIN_PATH: &str = "/api/login/anon";
/// 翻译路径。
pub(super) const TRANSLATE_PATH: &str = "/api/v1/translate";
/// 上游要求的来源头。
pub(super) const X_SOURCE: &str = "pc_plugin";
/// 固定 UA（与权威脚本一致）。
pub(super) const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// 上游请求超时：脚本 urlopen timeout=60s。
pub(super) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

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
/// SSE 分片，由 [`super::sse::SseDecoder`] 负责拼接）。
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
/// 服务端 async 编排则在 [`crate::ports::TranslationProvider`] 的 async 实现里用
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
