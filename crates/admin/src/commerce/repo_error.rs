//! commerce 双后端仓储的统一错误类型（G00-04）。
//!
//! SQLite 实现（[`super::sqlite_repo::SqliteCommerceRepo`]）与 PostgreSQL 实现
//! （[`super::pg::PgCommerceRepo`]）共用本错误类型，使 parity 测试可以用
//! `dyn CommerceRepo<Error = CommerceRepoError>` 跑同一套业务脚本。
//!
//! 既有 `CommerceService` 仍返回 [`crate::error::AdminError`]（HTTP 呈现不变）；
//! 新仓储是**增量**的数据访问层，不改动既有服务与 `Store` 接线。

/// commerce 仓储错误。
#[derive(Debug, thiserror::Error)]
pub enum CommerceRepoError {
    #[error("sqlite storage failure: {0}")]
    Sqlite(#[from] wxlike_sqlstore::Error),
    #[error("postgres storage failure: {0}")]
    Pg(#[from] sqlx::Error),
    /// 业务规则拒绝（余额/容量/状态/校验等），消息可直接用于测试断言。
    #[error("commerce business rule: {0}")]
    Business(String),
    #[error("commerce record not found")]
    NotFound,
    /// 唯一约束/幂等冲突。
    #[error("commerce conflict: {0}")]
    Conflict(String),
}

impl CommerceRepoError {
    pub fn business(msg: impl Into<String>) -> Self {
        Self::Business(msg.into())
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::Conflict(msg.into())
    }
}
