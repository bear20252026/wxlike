//! 翻译结果、请求与客户端配置 DTO。

use serde::{Deserialize, Serialize};

use super::mode::TranslationMode;

/// 默认 consent TTL：10 分钟（毫秒）。
const DEFAULT_CONSENT_TTL_MS: i64 = 10 * 60 * 1000;
/// 客户端直连受上游按 IP 限流；默认保守 30 次/分钟，防误触 429。
const DEFAULT_RATE_PER_MINUTE: u32 = 30;
/// 默认本地限流窗口：1 分钟（毫秒）。
const DEFAULT_RATE_WINDOW_MS: i64 = 60_000;
/// 默认请求超时：60 秒（毫秒）。
const DEFAULT_TIMEOUT_MS: u64 = 60_000;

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
            consent_ttl_ms: DEFAULT_CONSENT_TTL_MS,
            rate_per_minute: DEFAULT_RATE_PER_MINUTE,
            rate_window_ms: DEFAULT_RATE_WINDOW_MS,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            server_url: None,
        }
    }
}
