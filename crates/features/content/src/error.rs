//! content-v1 错误类型：bad_input/forbidden/not_found/conflict + not_implemented。

use serde_json::{json, Value};

#[derive(Debug, thiserror::Error)]
pub enum ContentError {
    #[error("bad_input: {0}")]
    BadInput(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not_found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    /// 外部通道缺失（真实推送/播放器/热度源）：明确 NOT_IMPLEMENTED，不伪造成功。
    #[error("not_implemented: {0}")]
    NotImplemented(String),
    #[error("storage: {0}")]
    Storage(#[from] rusqlite::Error),
    /// 注入端口/外部服务故障（如举报工单后端不可用）：HTTP 500，不得误判为 404/400。
    #[error("internal: {0}")]
    Internal(String),
}

impl ContentError {
    pub fn code(&self) -> &'static str {
        match self {
            ContentError::BadInput(_) => "bad_input",
            ContentError::Forbidden(_) => "forbidden",
            ContentError::NotFound(_) => "not_found",
            ContentError::Conflict(_) => "conflict",
            ContentError::NotImplemented(_) => "not_implemented",
            ContentError::Storage(_) => "internal",
            ContentError::Internal(_) => "internal",
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            ContentError::BadInput(_) => 400,
            ContentError::Forbidden(_) => 403,
            ContentError::NotFound(_) => 404,
            ContentError::Conflict(_) => 409,
            ContentError::NotImplemented(_) => 501,
            ContentError::Storage(_) => 500,
            ContentError::Internal(_) => 500,
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, ContentError::Storage(_) | ContentError::Internal(_))
    }

    pub fn body(&self) -> Value {
        json!({ "error": self.code(), "message": self.to_string() })
    }
}

pub type Result<T> = std::result::Result<T, ContentError>;
