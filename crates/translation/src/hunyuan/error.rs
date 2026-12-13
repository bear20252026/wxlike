//! 供应商错误：内部细粒度分类 → 对外 [`ProviderError`] 四变体。

use crate::ports::ProviderError;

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
    pub(super) fn new(kind: HunyuanFailure, message: impl Into<String>) -> Self {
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

    pub(super) fn transport() -> Self {
        Self::new(HunyuanFailure::Transport, "hunyuan transport unavailable")
    }
    pub(super) fn timeout() -> Self {
        Self::new(HunyuanFailure::Timeout, "hunyuan request timed out")
    }
    pub(super) fn auth_failed() -> Self {
        Self::new(
            HunyuanFailure::Auth,
            "hunyuan authentication rejected after one re-login",
        )
    }
    pub(super) fn rate_limited() -> Self {
        Self::new(HunyuanFailure::RateLimited, "hunyuan rate limited")
    }
    pub(super) fn upstream_bad_gateway(status: u16) -> Self {
        // 状态码是上游 HTTP 分类，不含正文；保留数字便于排障。
        Self::new(
            HunyuanFailure::UpstreamBadGateway,
            format!("hunyuan upstream status {status}"),
        )
    }
    pub(super) fn bad_status(status: u16) -> Self {
        Self::new(
            HunyuanFailure::BadResponse,
            format!("hunyuan unexpected status {status}"),
        )
    }
    pub(super) fn bad_response() -> Self {
        Self::new(HunyuanFailure::BadResponse, "hunyuan response unparseable")
    }
    pub(super) fn upstream_error() -> Self {
        Self::new(
            HunyuanFailure::BadResponse,
            "hunyuan upstream reported error",
        )
    }
    pub(super) fn unknown_language() -> Self {
        Self::new(
            HunyuanFailure::UnknownLanguage,
            "unsupported translation language",
        )
    }
    pub(super) fn too_long(_chars: usize) -> Self {
        Self::new(HunyuanFailure::TooLong, "text exceeds 10000 characters")
    }
    pub(super) fn empty_result() -> Self {
        Self::new(
            HunyuanFailure::EmptyResult,
            "hunyuan returned an empty translation",
        )
    }
    pub(super) fn empty_input() -> Self {
        Self::new(HunyuanFailure::EmptyInput, "empty translation input")
    }
    pub(super) fn content_blocked() -> Self {
        Self::new(
            HunyuanFailure::ContentBlocked,
            "hunyuan content filter blocked translation",
        )
    }
    pub(super) fn internal() -> Self {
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
