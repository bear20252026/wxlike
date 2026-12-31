//! 身份域的最小 SQL 执行面：文本/整数参数、按列类型取一行。
//!
//! 只服务“状态机 SQL 不想为 PG 再抄一遍”的场景；事务仍由调用方的
//! `Db::with_tx` 负责。

use async_trait::async_trait;
use rusqlite::Connection;

use crate::{IdError, Result};

/// 端口无关的一条绑定参数：二维码状态机只用到文本与整数。
#[derive(Clone, Debug)]
pub enum SqlParam {
    Text(String),
    Int(i64),
    /// 文本列的显式 NULL（PG 下绑定为 `TEXT` 类型空值，避免无类型 NULL
    /// 进入 `COALESCE`/比较时被推断成 `INT8` 而报类型不匹配）。
    NullText,
    /// 整数列的显式 NULL（如治理的 `suspended_until_ms` 永久封禁）。
    NullInt,
}

/// 查询结果列的目标类型。端口实现按它取值，避免把整数列读成文本。
#[derive(Clone, Copy, Debug)]
pub enum ColKind {
    Text,
    Int,
    OptText,
    OptInt,
}

/// 端口返回的一列值。
#[derive(Clone, Debug)]
pub enum SqlValue {
    Null,
    Text(String),
    Int(i64),
}

impl SqlValue {
    pub fn into_text(self) -> Result<String> {
        match self {
            Self::Text(v) => Ok(v),
            Self::Int(_) | Self::Null => Err(IdError::Corrupt("sql port.column type")),
        }
    }

    pub fn into_int(self) -> Result<i64> {
        match self {
            Self::Int(v) => Ok(v),
            Self::Text(_) | Self::Null => Err(IdError::Corrupt("sql port.column type")),
        }
    }

    pub fn into_opt_int(self) -> Result<Option<i64>> {
        match self {
            Self::Null => Ok(None),
            Self::Int(v) => Ok(Some(v)),
            Self::Text(_) => Err(IdError::Corrupt("sql port.column type")),
        }
    }
}

/// 后端无关的最小执行面：`exec` 写、`query` 读一行。
///
/// 平台侧把存储句柄适配到这个 trait，于是同一份域 SQL 在 SQLite 与
/// PostgreSQL 上都跑；identity 自身用 [`SqliteExec`] 适配。
///
/// 单一 async 端口：PG 后端原生 `sqlx` `.await`；SQLite 后端在端口实现内把
/// rusqlite 调用收进 `tokio::task::spawn_blocking`（事务保持在同一阻塞闭包内）。
///
/// 不设 `Send + Sync` 超界：域内 SQLite 直连测试适配器持有 `&Connection`，而
/// rusqlite `Connection` 不是 `Sync`；平台生产适配器按需自身满足跨线程语义。
#[async_trait(?Send)]
pub trait SqlExec {
    async fn exec(&self, sql: &str, params: &[SqlParam]) -> Result<usize>;
    async fn query(
        &self,
        sql: &str,
        params: &[SqlParam],
        kinds: &[ColKind],
    ) -> Result<Option<Vec<SqlValue>>>;

    /// 多行查询：用于列表类 repo（作业列表、会话列表）。
    async fn query_many(
        &self,
        sql: &str,
        params: &[SqlParam],
        kinds: &[ColKind],
    ) -> Result<Vec<Vec<SqlValue>>>;

    /// 插入一行并返回自增主键。SQLite 走 `last_insert_rowid()`；PG 适配器
    /// 负责把 `RETURNING <returning_col>` 补到同一条 INSERT 上——调用方的 SQL
    /// 不写方言。`returning_col` 必须是该表自增主键列名（当前各审计/偏好表均为 `seq`），
    /// 由调用方显式给出，避免适配器硬编码列名（#635 P2）。
    async fn insert_returning(&self, sql: &str, params: &[SqlParam], returning_col: &str) -> Result<i64>;

    /// 表/视图是否存在。治理域要判断平台 `users` 表是否已建（identity 独立
    /// 测试库没有它），这个探测不能写死 `sqlite_master`。
    async fn table_exists(&self, name: &str) -> Result<bool>;
}

/// identity 自带的后端：直接走 `rusqlite`。
pub struct SqliteExec<'a>(pub &'a Connection);

fn sqlite_param(p: &SqlParam) -> rusqlite::types::Value {
    match p {
        SqlParam::Text(v) => rusqlite::types::Value::Text(v.clone()),
        SqlParam::Int(v) => rusqlite::types::Value::Integer(*v),
        SqlParam::NullText | SqlParam::NullInt => rusqlite::types::Value::Null,
    }
}

fn sqlite_cell(kind: &ColKind, raw: rusqlite::types::ValueRef<'_>) -> Result<SqlValue> {
    match (kind, raw) {
        (ColKind::Text | ColKind::OptText, rusqlite::types::ValueRef::Text(v)) => {
            Ok(SqlValue::Text(String::from_utf8_lossy(v).into_owned()))
        }
        (ColKind::Int | ColKind::OptInt, rusqlite::types::ValueRef::Integer(v)) => {
            Ok(SqlValue::Int(v))
        }
        _ => Err(IdError::Corrupt("sql port.column type")),
    }
}

fn sqlite_values(row: &rusqlite::Row<'_>, kinds: &[ColKind]) -> Result<Vec<SqlValue>> {
    let mut out = Vec::with_capacity(kinds.len());
    for (i, kind) in kinds.iter().enumerate() {
        let raw = row.get_ref(i)?;
        let value = match raw {
            rusqlite::types::ValueRef::Null => SqlValue::Null,
            other => sqlite_cell(kind, other)?,
        };
        out.push(value);
    }
    Ok(out)
}

#[async_trait(?Send)]
impl SqlExec for SqliteExec<'_> {
    async fn exec(&self, sql: &str, params: &[SqlParam]) -> Result<usize> {
        let values: Vec<_> = params.iter().map(sqlite_param).collect();
        Ok(self
            .0
            .execute(sql, rusqlite::params_from_iter(values.iter()))?)
    }

    async fn query(
        &self,
        sql: &str,
        params: &[SqlParam],
        kinds: &[ColKind],
    ) -> Result<Option<Vec<SqlValue>>> {
        let values: Vec<_> = params.iter().map(sqlite_param).collect();
        let mut stmt = self.0.prepare(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(values.iter()))?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(sqlite_values(row, kinds)?))
    }

    async fn query_many(
        &self,
        sql: &str,
        params: &[SqlParam],
        kinds: &[ColKind],
    ) -> Result<Vec<Vec<SqlValue>>> {
        let values: Vec<_> = params.iter().map(sqlite_param).collect();
        let mut stmt = self.0.prepare(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(values.iter()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(sqlite_values(row, kinds)?);
        }
        Ok(out)
    }

    async fn insert_returning(
        &self,
        sql: &str,
        params: &[SqlParam],
        _returning_col: &str,
    ) -> Result<i64> {
        self.exec(sql, params).await?;
        Ok(self.0.last_insert_rowid())
    }

    async fn table_exists(&self, name: &str) -> Result<bool> {
        let n: i64 = self.0.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1",
            rusqlite::params![name],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }
}
