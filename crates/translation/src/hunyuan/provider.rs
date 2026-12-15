//! 混元供应商主体：构造、同步翻译内核、async trait 适配与进程内辅助函数。

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

use crate::ports::{ProviderError, Translation, TranslationProvider};

use super::auth::AuthCache;
use super::error::HunyuanError;
use super::lang::normalize_language;
use super::sse::{parse_json_body, SseDecoder};
use super::transport::{
    HttpResponse, HttpTransport, TransportErrorKind, UreqTransport, DEFAULT_TIMEOUT,
    TRANSLATE_PATH, USER_AGENT, X_SOURCE,
};
use super::{HunyuanProvider, DEFAULT_BASE_URL, MAX_CHARS, PROVIDER_ID, SCENE_AUTO};

// HTTP 状态码区间上界（下界 200/500 为常见值，仅把非常见上界提为常量）。
const HTTP_OK_MAX: u16 = 299;
const HTTP_SERVER_ERROR_MAX: u16 = 599;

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
            auth: Arc::new(std::sync::Mutex::new(None)),
            login_lock: Arc::new(std::sync::Mutex::new(())),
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

    pub(super) fn login_url(&self) -> String {
        format!("{}{}", self.base_url, super::transport::ANON_LOGIN_PATH)
    }

    fn translate_url(&self) -> String {
        format!("{}{}", self.base_url, TRANSLATE_PATH)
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
                500..=HTTP_SERVER_ERROR_MAX => {
                    return Err(HunyuanError::upstream_bad_gateway(response.status))
                }
                200..=HTTP_OK_MAX => return self.parse_response(&response, &source_norm, target),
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
        {
            // 末 6 字节（10..16）放到 u64 的低 6 位，高 2 字节补 0；避免逐下标魔法数字。
            let mut tail = [0u8; 8];
            tail[2..].copy_from_slice(&bytes[10..16]);
            u64::from_be_bytes(tail)
        }
    )
}
