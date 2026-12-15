//! 客户端翻译可区分错误：稳定错误码、错误类型与混元错误映射。

use crate::hunyuan::{HunyuanError, HunyuanFailure};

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
