//! `server_proxy` 回退客户端（客户端 → 我方服务端，不接触混元 token）。

use std::time::Duration;

use crate::hunyuan::{HttpTransport, TransportErrorKind};

use super::config::{DirectTranslateRequest, DirectTranslation};
use super::error::{DirectErrorCode, DirectTranslationError};
use super::mode::TranslationMode;

/// 成功 HTTP 状态码下界（含）。
const STATUS_OK_MIN: u16 = 200;
/// 成功 HTTP 状态码上界（不含）：`[200, 300)`。
const STATUS_OK_MAX_EXCLUSIVE: u16 = 300;
/// 网关超时（504）。
const STATUS_GATEWAY_TIMEOUT: u16 = 504;
/// 服务不可用（503）。
const STATUS_SERVICE_UNAVAILABLE: u16 = 503;
/// 代理请求超时（秒）。
const PROXY_TIMEOUT_SECS: u64 = 60;

/// 经我方服务端代理翻译的薄客户端（`server_proxy` 模式）。
///
/// 复用同一个同步 [`HttpTransport`] 抽象；生产用 [`crate::hunyuan::UreqTransport`]，测试注入 fake。
/// 它只与 WxLike 服务器通信，请求体不含混元凭据。
pub struct ServerProxyClient<T: HttpTransport = crate::hunyuan::UreqTransport> {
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
                Duration::from_secs(PROXY_TIMEOUT_SECS),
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

        if !(STATUS_OK_MIN..STATUS_OK_MAX_EXCLUSIVE).contains(&response.status) {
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
        STATUS_GATEWAY_TIMEOUT => DirectErrorCode::Timeout,
        409 => DirectErrorCode::Cancelled,
        STATUS_SERVICE_UNAVAILABLE => DirectErrorCode::UpstreamUnavailable,
        _ => DirectErrorCode::UpstreamUnavailable,
    };
    let code = mapped.unwrap_or(fallback);
    DirectTranslationError::new(code, format!("server proxy status {status}"))
}
