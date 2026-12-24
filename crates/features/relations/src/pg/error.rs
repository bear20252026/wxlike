//! 原生 PostgreSQL 关系仓储错误（#684 3B-5）。
//!
//! sqlx 错误透传，未找到 / 冲突 / 入参非法显式区分（fail-closed）。关系域不依赖
//! 平台错误类型，业务变体只存类别文本，不把存储错误伪装成成功。

use thiserror::Error;

/// PG 关系仓储错误。
#[derive(Debug, Error)]
pub enum PgRelError {
    /// sqlx / 连接层错误。
    #[error("PostgreSQL relations storage failure: {0}")]
    Sql(#[from] sqlx::Error),
    /// 关系不存在（0 行命中的条件更新 / 读取）。
    #[error("not_found: {0}")]
    NotFound(String),
    /// 唯一约束冲突 / 状态冲突。
    #[error("conflict: {0}")]
    Conflict(String),
    /// 入参非法。
    #[error("bad_input: {0}")]
    BadInput(String),
    /// 内部不一致（读不出合法行）。
    #[error("internal: {0}")]
    Internal(String),
}

/// PG 关系仓储结果别名。
pub type PgRelResult<T> = std::result::Result<T, PgRelError>;
