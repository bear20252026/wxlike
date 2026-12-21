//! favorites-v1 错误类型：稳定契约码（bad_input/forbidden/not_found/conflict）。
//!
//! 与 `contracts/domains/favorites/contract.json` 的 `error_codes` 对齐；
//! 笔记乐观锁冲突额外携带 `current_version`，由 http 层放进错误体。

use serde_json::{json, Value};

#[derive(Debug, thiserror::Error)]
pub enum FavError {
    #[error("bad_input: {0}")]
    BadInput(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not_found: {0}")]
    NotFound(String),
    /// 笔记版本冲突；`current` 是服务端当前版本，必须随错误体返回。
    #[error("conflict: expected {expected}, current {current}")]
    VersionConflict { expected: i64, current: i64 },
    /// 一般冲突（由 content 权威对象错误映射而来，无版本号语义）。
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not_implemented: {0}")]
    NotImplemented(String),
    #[error("storage: {0}")]
    Storage(#[from] rusqlite::Error),
    /// 注入端口/外部服务故障：HTTP 500（与 content 域 `ContentError::Internal` 对齐）。
    #[error("internal: {0}")]
    Internal(String),
}

impl FavError {
    pub fn code(&self) -> &'static str {
        match self {
            FavError::BadInput(_) => "bad_input",
            FavError::Forbidden(_) => "forbidden",
            FavError::NotFound(_) => "not_found",
            FavError::VersionConflict { .. } | FavError::Conflict(_) => "conflict",
            FavError::NotImplemented(_) => "not_implemented",
            FavError::Storage(_) => "internal",
            FavError::Internal(_) => "internal",
        }
    }

    /// 映射到 HTTP 状态码（服务端挂载层使用；桥侧按状态码分类）。
    pub fn status(&self) -> u16 {
        match self {
            FavError::BadInput(_) => 400,
            FavError::Forbidden(_) => 403,
            FavError::NotFound(_) => 404,
            FavError::VersionConflict { .. } | FavError::Conflict(_) => 409,
            FavError::NotImplemented(_) => 501,
            FavError::Storage(_) => 500,
            FavError::Internal(_) => 500,
        }
    }

    pub fn retryable(&self) -> bool {
        matches!(self, FavError::Storage(_) | FavError::Internal(_))
    }

    /// 错误信封体（`{"error": code, "message": ..., "current_version"?}`）。
    pub fn body(&self) -> Value {
        let mut body = json!({ "error": self.code(), "message": self.to_string() });
        if let FavError::VersionConflict { current, .. } = self {
            body["current_version"] = json!(current);
        }
        body
    }
}

pub type Result<T> = std::result::Result<T, FavError>;
